use agentix_api::embeddings::EmbeddingProfile;
use agentix_store::{Record, Store, COLLECTIONS};
use serde_json::json;
#[path = "support/http.rs"]
mod http;

#[tokio::test]
async fn complete_profile_is_checked_on_local_remote_reads_and_writes() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let mut profile = EmbeddingProfile::qwen("a".repeat(64), 8192);
    profile.dimensions = 4;
    let store = Store::open_with_profile(directory.path(), profile.clone()).await?;
    for &collection in COLLECTIONS {
        let row = json!({"repo_path":"repo","repo":"repo","file_path":"a.rs","source_path":"a.md","chunk_index":0,"number":1,"comment_id":1,"comment_type":"issue","content":"needle profile migration"});
        store
            .put(
                collection,
                vec![Record {
                    row,
                    embedding: Some(vec![1., 0., 0., 0.]),
                }],
            )
            .await?;
    }
    let server = http::StorageServer::start(store, Some(http::TOKEN.into()))?;
    let remote =
        Store::connect_with_profile(&server.url, Some(http::TOKEN.into()), profile.clone()).await?;
    for &collection in COLLECTIONS {
        assert_eq!(remote.count(collection, "true").await?, 1);
    }
    let mut incompatible = profile.clone();
    incompatible.query_instruction.push_str(" changed");
    let race = tempfile::tempdir()?;
    let first = Store::open_with_profile(race.path(), profile.clone()).await?;
    let stale = Store::open_with_profile(race.path(), incompatible.clone()).await?;
    first
        .set_metadata("repo_index", "first", json!({"hash":"initial"}))
        .await?;
    assert!(stale.put("documents",vec![Record {row:json!({"repo_path":"wrong","source_path":"wrong.md","chunk_index":0,"content":"wrong profile"}),embedding:Some(vec![1.,0.,0.,0.])}]).await.is_err());
    assert!(stale.count("documents", "true").await.is_err());
    let metadata_only = tempfile::tempdir()?;
    let pending = Store::open_with_profile(metadata_only.path(), profile.clone()).await?;
    pending
        .set_metadata("repo_index", "pending", json!({"hash":"unchanged"}))
        .await?;
    drop(pending);
    assert!(
        Store::open_with_profile(metadata_only.path(), incompatible.clone())
            .await
            .is_err()
    );
    assert!(
        Store::open_with_profile(directory.path(), incompatible.clone())
            .await
            .is_err()
    );
    assert!(
        Store::connect_with_profile(&server.url, Some(http::TOKEN.into()), incompatible)
            .await
            .is_err()
    );
    assert!(
        Store::connect(&server.url, Some(http::TOKEN.into()), &profile.model_id, 4)
            .await
            .is_err()
    );
    assert!(Store::open(directory.path(), &profile.model_id, 4)
        .await
        .is_err());
    assert!(remote.put("documents",vec![Record {row:json!({"repo_path":"repo","source_path":"bad.md","chunk_index":0,"content":"bad"}), embedding:Some(vec![1.,1.,1.,1.])}]).await.is_err());
    let old = tempfile::tempdir()?;
    let legacy = Store::open(old.path(), &profile.model_id, 4).await?;
    legacy.put("code_chunks",vec![Record {row:json!({"repo_path":"old","file_path":"old.rs","chunk_index":0,"content":"legacy"}),embedding:Some(vec![1.,0.,0.,0.])}]).await?;
    assert!(Store::open_with_profile(old.path(), profile.clone())
        .await
        .is_err());
    assert_eq!(
        Store::open(old.path(), &profile.model_id, 4)
            .await?
            .count("code_chunks", "true")
            .await?,
        1
    );
    // The new store remains intact and independently reopenable after legacy rollback.
    assert_eq!(
        Store::open_with_profile(directory.path(), profile)
            .await?
            .count("code_chunks", "true")
            .await?,
        1
    );
    Ok(())
}
