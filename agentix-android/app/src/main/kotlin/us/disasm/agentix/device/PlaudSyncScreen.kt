package us.disasm.agentix.device

import android.text.format.Formatter
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.Button
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import us.disasm.agentix.core.plaud.PlaudProtocol

@Composable
fun PlaudSyncStatus(controller: PlaudSyncController) {
    val context = LocalContext.current
    val lifecycle = (context as? ComponentActivity)?.lifecycle
    DisposableEffect(controller, lifecycle) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_STOP) controller.cancel()
        }
        lifecycle?.addObserver(observer)
        onDispose { lifecycle?.removeObserver(observer); controller.cancel() }
    }
    val progress = controller.progress
    if (controller.deviceReport.isNotEmpty()) {
        androidx.compose.foundation.text.selection.SelectionContainer {
            Text(controller.deviceReport, style = MaterialTheme.typography.bodySmall)
        }
        TextButton(enabled = !controller.busy, onClick = {
            context.getSystemService(android.content.ClipboardManager::class.java)
                .setPrimaryClip(android.content.ClipData.newPlainText("Plaud device information", controller.deviceReport))
        }) { Text("Copy device report") }
    }
    Text(progress.message, color = if (controller.failed) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurface)
    if (progress.totalBytes > 0 && controller.busy) {
        LinearProgressIndicator(progress = { (progress.bytes.toFloat() / progress.totalBytes).coerceIn(0f, 1f) }, modifier = Modifier.fillMaxWidth())
        Text("${Formatter.formatFileSize(context, progress.bytes)} / ${Formatter.formatFileSize(context, progress.totalBytes)}")
    }
    if (controller.busy) TextButton(onClick = { controller.cancel() }) { Text("Stop sync") }
}

@Composable
fun PlaudSyncActions(device: RecorderAdvertisement, controller: PlaudSyncController, scanner: PlaudScanner) {
    var token by remember(device.identity) { mutableStateOf("") }
    var editing by remember(device.identity) { mutableStateOf(!controller.hasToken(device.identity)) }
    var message by remember(device.identity) { mutableStateOf<String?>(null) }
    var confirmSwitch by remember(device.identity) { mutableStateOf(false) }
    var confirmRaw by remember(device.identity) { mutableStateOf(false) }
    val context = LocalContext.current
    androidx.compose.foundation.text.selection.SelectionContainer {
        Text(device.advertisementReport, style = MaterialTheme.typography.bodySmall)
    }
    TextButton(onClick = {
        context.getSystemService(android.content.ClipboardManager::class.java)
            .setPrimaryClip(android.content.ClipData.newPlainText("Plaud advertisement diagnostics", device.advertisementReport))
    }) { Text("Copy advertisement report") }
    TextButton(onClick = { confirmRaw = true }) { Text("Copy full advertisement data") }
    if (confirmRaw) AlertDialog(
        onDismissRequest = { confirmRaw = false },
        title = { Text("Copy full manufacturer data?") },
        text = { Text("This diagnostic includes raw Bluetooth manufacturer bytes and may contain the recorder serial number. Copy it only if you want to share those bytes for diagnosis. It includes only broadcast manufacturer data, without audio or app-stored binding tokens.") },
        confirmButton = { TextButton(onClick = {
            confirmRaw = false
            context.getSystemService(android.content.ClipboardManager::class.java)
                .setPrimaryClip(android.content.ClipData.newPlainText("Full manufacturer advertisement data", device.fullAdvertisementReport))
        }) { Text("Copy full data") } },
        dismissButton = { TextButton(onClick = { confirmRaw = false }) { Text("Cancel") } },
    )
    if (!device.identity.startsWith("serial:")) Text("Stable recorder identity is unavailable. Saved setup and partial downloads are tied to this address and may not survive address changes.")
    Button(enabled = !controller.busy, onClick = { scanner.stop(); controller.inspect(device.address) }) { Text("Read device information") }
    Text("Reads firmware and model over Bluetooth. No binding token is needed. Missing values are reported as unavailable.", style = MaterialTheme.typography.bodySmall)
    if (editing) {
        Text("First identify this candidate as your recorder. If it was paired with the Plaud app, enter its existing 32-character binding token to preserve that binding. This is not your server token or Plaud password.")
        OutlinedTextField(
            value = token,
            onValueChange = { token = it; message = null },
            label = { Text("Plaud binding token") },
            visualTransformation = PasswordVisualTransformation(),
            singleLine = true,
            enabled = !controller.busy,
            isError = token.isNotEmpty() && !PlaudProtocol.validToken(token),
            modifier = Modifier.fillMaxWidth(),
        )
        Button(enabled = !controller.busy && PlaudProtocol.validToken(token), onClick = {
            if (controller.saveToken(device.identity, token)) {
                token = ""
                editing = false
                message = "Binding token saved privately. Ready to sync."
            } else message = "Could not save the binding token."
        }) { Text("Save binding token") }
    } else {
        Button(enabled = !controller.busy, onClick = { scanner.stop(); controller.sync(device) }) { Text("Sync recordings") }
        TextButton(enabled = !controller.busy, onClick = { editing = true }) { Text("Change binding token") }
    }
    message?.let { Text(it) }
    TextButton(enabled = !controller.busy, onClick = { confirmSwitch = true }) { Text("Use this Plaud with Agentix") }
    if (confirmSwitch) AlertDialog(
        onDismissRequest = { confirmSwitch = false },
        title = { Text("Switch this Plaud to Agentix?") },
        text = { Text("This clears the existing app binding and recorder settings and restarts the device. Existing recordings are preserved. The official Plaud app will need to pair again if you switch back. Do this only after stopping recording. Agentix will save a private token for future syncs.") },
        confirmButton = { TextButton(onClick = {
            confirmSwitch = false
            token = ""
            scanner.stop()
            controller.switchBindingAfterConfirmation(device)
            editing = false
        }) { Text("Switch to Agentix") } },
        dismissButton = { TextButton(onClick = { confirmSwitch = false }) { Text("Cancel") } },
    )
    Text("Sync copies recordings into Inbox. Keep Devices open and your Plaud nearby. Leaving stops safely; retry resumes partial downloads.", style = MaterialTheme.typography.bodySmall)
}

@Composable
fun RecordingServerControls() {
    val context = LocalContext.current
    var enabled by remember { mutableStateOf(RecordingServerSync.enabled(context)) }
    val settings = remember { us.disasm.agentix.settings.AssistantSettings(context) }
    val lifecycle = (context as? ComponentActivity)?.lifecycle
    DisposableEffect(lifecycle) {
        val observer = LifecycleEventObserver { _, event -> if (event == Lifecycle.Event.ON_STOP) RecordingServerSync.cancel() }
        lifecycle?.addObserver(observer)
        onDispose { lifecycle?.removeObserver(observer); RecordingServerSync.cancel() }
    }
    Text("Server recordings", style = MaterialTheme.typography.titleMedium)
    Text("Destination: ${settings.endpoint()}. Uploads use your existing backend connection and owner token. Originals stay on this phone and the Plaud.")
    androidx.compose.foundation.layout.Row {
        androidx.compose.material3.Checkbox(checked = enabled, onCheckedChange = {
            if (RecordingServerSync.enable(context, it)) enabled = it
        })
        Text("Enable recording uploads")
    }
    Text("With uploads enabled, Sync recordings also sends completed imports to this server. You can sync existing imports without connecting the Plaud.", style = MaterialTheme.typography.bodySmall)
    Button(enabled = enabled && !RecordingServerSync.busy, onClick = { RecordingServerSync.start(context) }) { Text("Sync to server") }
    if (RecordingServerSync.busy) TextButton(onClick = { RecordingServerSync.cancel() }) { Text("Stop server sync") }
    Text(RecordingServerSync.status)
}
