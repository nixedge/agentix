use axum::{
    body::Body,
    http::{HeaderMap, HeaderValue, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use hyper::Request;
use hyper_util::rt::TokioIo;
use std::path::Path;
use tokio::net::UnixStream;

#[derive(Clone)]
pub(super) struct BackendUnavailable;

/// Forward an HTTP request to a backend Unix socket.
///
/// Connects fresh per-request (no pooling needed for local IPC).
/// Streams the response body without buffering so SSE works correctly.
pub async fn forward(
    socket: &Path,
    method: Method,
    uri: &str,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let stream = match UnixStream::connect(socket).await {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!(socket = %socket.display(), err = %e, "backend socket unavailable");
            let mut resp = (
                StatusCode::SERVICE_UNAVAILABLE,
                format!("backend unavailable: {e}"),
            )
                .into_response();
            resp.headers_mut()
                .insert("retry-after", HeaderValue::from_static("1"));
            resp.extensions_mut().insert(BackendUnavailable);
            return resp;
        }
    };

    let io = TokioIo::new(stream);
    let (mut sender, conn) = match hyper::client::conn::http1::handshake(io).await {
        Ok(pair) => pair,
        Err(e) => {
            return (
                StatusCode::BAD_GATEWAY,
                format!("backend handshake failed: {e}"),
            )
                .into_response()
        }
    };

    // Drive the connection in the background
    tokio::spawn(async move {
        if let Err(e) = conn.await {
            tracing::debug!("backend connection closed: {e}");
        }
    });

    // Build a hyper request from the parts we have
    let uri_parsed: Uri = match uri.parse() {
        Ok(u) => u,
        Err(e) => {
            return (StatusCode::INTERNAL_SERVER_ERROR, format!("bad uri: {e}")).into_response()
        }
    };

    let mut builder = Request::builder().method(method).uri(uri_parsed);
    // Copy headers; hyper requires a `host` header for HTTP/1.1
    for (name, value) in &headers {
        builder = builder.header(name, value);
    }
    if !headers.contains_key("host") {
        builder = builder.header("host", "localhost");
    }

    let hyper_req = match builder.body(body) {
        Ok(r) => r,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("request build failed: {e}"),
            )
                .into_response()
        }
    };

    let hyper_resp = match sender.send_request(hyper_req).await {
        Ok(r) => r,
        Err(e) => {
            return (
                StatusCode::BAD_GATEWAY,
                format!("backend request failed: {e}"),
            )
                .into_response()
        }
    };

    // Convert hyper response to axum response, preserving status + headers + streaming body
    let (parts, incoming) = hyper_resp.into_parts();
    let mut resp = Response::builder().status(parts.status);
    for (name, value) in &parts.headers {
        resp = resp.header(name, value);
    }
    resp.body(Body::new(incoming))
        .unwrap_or_else(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Context, Result};
    use std::time::Duration;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::UnixListener,
        sync::oneshot,
        time::timeout,
    };

    async fn connection_is_released(
        response: &'static [u8],
        cancel_before_headers: bool,
    ) -> Result<()> {
        let temp = tempfile::tempdir()?;
        let socket = temp.path().join("backend.sock");
        let listener = UnixListener::bind(&socket)?;
        let (received_tx, received_rx) = oneshot::channel();
        let backend = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await?;
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                let byte = stream.read_u8().await?;
                request.push(byte);
            }
            if !cancel_before_headers {
                stream.write_all(response).await?;
            }
            let _ = received_tx.send(());
            let mut byte = [0];
            let read = timeout(Duration::from_secs(2), stream.read(&mut byte)).await??;
            anyhow::ensure!(read == 0, "unexpected additional request bytes");
            Ok::<_, anyhow::Error>(())
        });
        if cancel_before_headers {
            let request = tokio::spawn(async move {
                forward(
                    &socket,
                    Method::GET,
                    "/test",
                    HeaderMap::new(),
                    Body::empty(),
                )
                .await
            });
            received_rx.await?;
            request.abort();
            let _ = request.await;
        } else {
            let response = forward(
                &socket,
                Method::GET,
                "/test",
                HeaderMap::new(),
                Body::empty(),
            )
            .await;
            assert_eq!(response.status(), StatusCode::OK);
            received_rx.await?;
            if response.headers().contains_key("content-length") {
                assert_eq!(
                    axum::body::to_bytes(response.into_body(), 1024).await?,
                    "OK"
                );
            } else {
                drop(response);
            }
        }
        backend.await.context("backend task failed")??;
        Ok(())
    }

    #[tokio::test]
    async fn completed_requests_release_backend_sockets() -> Result<()> {
        for _ in 0..64 {
            connection_is_released(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nOK", false)
                .await?;
        }
        Ok(())
    }

    #[tokio::test]
    async fn cancelled_requests_release_backend_sockets_before_headers() -> Result<()> {
        connection_is_released(b"", true).await
    }

    #[tokio::test]
    async fn dropped_streaming_responses_release_backend_sockets() -> Result<()> {
        connection_is_released(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nhi!\r\n",
            false,
        )
        .await
    }
}
