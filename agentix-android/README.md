# agentix-android

A native Kotlin/Jetpack Compose client for the Agentix assistant, with optional Plaud Note NB-100 integration. It provides a selectable Android voice assistant, on-device instruction transcription, offline spoken replies, opt-in HTTPS assistant commands with durable retries, local phone note recording and explicit Bluetooth recording sync.

Plaud sync copies supported protocol10 recordings into the phone's Inbox as playable Ogg Opus audio, with retained partials for retry and duplicate prevention. Explicitly opt in to recording uploads on Devices to sync those imports to the configured Agentix server. Upload state survives restart and pins uncertain requests to their original server. The server stores original audio and Sled metadata, retries local transcription, and indexes transcript notes through the existing LanceDB pipeline. Inbox distinguishes phone-only, unresolved upload, stored audio, transcription and search status. Physical NB-100/Pixel/server acceptance is pending; unknown firmware/layouts fail visibly. No tasks are automatically executed from recordings. Opt-in one-off reminders use local phone alarms and Android notifications; see the [reminder deployment and phone checkpoint](../specs/028-reminders/quickstart.md). Saving a server address does not contact the server or upload audio.

On Devices, explicitly **Sync recordings** using the existing private Plaud binding token, or choose **Use this Plaud with Agentix** and review its separate confirmation. That action clears the previous app binding and recorder settings, preserves recordings, and restarts the recorder. It never happens automatically after an authentication error. After restart, wake the recorder and explicitly sync. No device deletion or firmware update commands are implemented. Keep Devices open while syncing; leaving/backgrounding stops safely. See [Plaud setup and physical acceptance](../specs/037-plaud-sync/quickstart.md).

## Build with Nix

From the **repository root**, not this subdirectory:

```bash
nix build .#agentix-android
```

The unsigned APK is `result/share/agentix-android/agentix-android-debug-unsigned.apk`. The derivation runs `:core:test` and `:app:lintDebug`; their reports are under `result/share/agentix-android/reports/`. Gradle does not sign this build or generate a debug key.

The flake pins Gradle 8.14.4, JDK 17, Android API 35, and build tools 35.0.0. The Android shell is separate from the Rust/CUDA development shell. Nix accepts the Android SDK license for this environment; SDK binaries are unfree upstream distributions. No host Android SDK or Java installation is required.

For interactive development:

```bash
nix develop .#android
cd agentix-android
gradle :app:assembleDebug :core:test :app:lintDebug
```

Use the Nix-provided `gradle` command; there is no independent Gradle wrapper download. Interactive builds may fetch dependencies from Google/Maven/Gradle repositories. Canonical Nix builds use the checked-in dependency snapshot instead.

## Install and try

Enable USB debugging on an Android 8.0+ phone, connect it, and authorize the computer. From the repository root:

```bash
nix develop .#android --command adb devices
android_state="$(cd .. && pwd)/.android-state"
nix run .#agentix-android-sign -- \
  result/share/agentix-android/agentix-android-debug-unsigned.apk \
  "$android_state/apks/agentix-signed.apk" \
  "$android_state/signing/debug.keystore" \
  agentix-debug \
  "$android_state/signing/keystore-password"
nix develop .#android --command adb install -r "$android_state/apks/agentix-signed.apk"
```

Application ID: `us.disasm.agentix`. Display name: `agentix-android`.

Create the output directory first. The wrapper requires an existing persistent keystore, its alias and a password file containing the password on its first line; it never creates or rotates keys. Supply these paths at runtime, including in CI, and keep both files out of the repository and Nix store. Back up the key securely: use the same key for every update. The wrapper aligns, signs and verifies a separate APK, leaving the unsigned build unchanged. It refuses existing output; choose a fresh filename for each build. See the [Android apksigner reference](https://developer.android.com/tools/apksigner).

The example uses `.android-state` beside this repository's sibling worktrees, on their persistent host mount. Use mode0700 for its state/signing directories and0600 for the keystore/password file. Verify the mount before placing secrets there: a jail's ordinary `$HOME` may be ephemeral. An encrypted backup of the key and password is still needed independently of that host.

Older builds used an ephemeral debug key. Moving from those builds requires a one-time replacement because their signatures differ. Uninstalling erases recordings, preferences and pending instructions: refresh and verify a private backup before replacing an existing installation, and restore it before launching the new app. Runtime permissions may need to be granted again. The APK remains debuggable; release hardening and store publication are separate work.

On Devices, wake the Plaud, disconnect any official-app connection, and tap Scan. Grant permission, then tap Scan again to begin discovery. Scanning stops after 15 seconds, when leaving Devices, or when the activity is backgrounded. Android versions before 12 also require Location services for BLE scanning. A displayed project code is advertisement metadata, not a verified model/firmware result.

Select **Read device information** to read the recorder's firmware, hardware, software, model and manufacturer directly over Bluetooth without a binding token or vendor commands. Select **Copy device report** to collect those values, read errors and the discovered GATT service/characteristic UUIDs for remote diagnosis. Missing/unreadable firmware is reported explicitly; there is no inferred version. Keep Devices open until inspection completes. The phone can be attached to your own laptop; it does not need to be connected to the Agentix development server. See the [remote firmware quickstart](../specs/037-plaud-sync/quickstart.md).

The owner's recorder omits the standard firmware service. Devices now also shows **advertisement diagnostics v2** on each scan result: advertised firmware, separate advertised protocol, manufacturer identifiers and a serial-free project/version byte prefix. Use **Copy advertisement report** to return those values without connecting, entering a token or switching binding. Unsupported/malformed layouts remain explicit. No complete manufacturer payload or serial number is copied.

Identity diagnostics v3 also reports a hashed advertised serial fingerprint. When valid, that fingerprint identifies the recorder across changing MAC addresses for card deduplication, saved tokens and new downloads; the latest address is used only for connection. Compare copied fingerprints across rescans to verify actual device behavior. Missing identity is explicitly address-only. Previous MAC-keyed files/preferences are preserved without automatic migration or cross-device merging.

Candidate diagnostics v4 selects manufacturer data actually present (including observed0x005d), reports name-only versus recognized-layout discovery, and does not treat arbitrary project-like bytes as identification. Manufacturer/company ID alone does not identify a Plaud product. **Copy full advertisement data** has a separate confirmation because raw manufacturer bytes may contain serial numbers; the normal report remains redacted. Unsupported layouts do not become guessed firmware/identity values. No official app is needed for either report.

On Settings, configure the HTTPS base address (default `https://ai.lan.disasm.us`), optionally enter the runtime owner token, explicitly enable the assistant backend and Save. All turns use one contract at `POST /v1/assistant/tell`, with optional enrolled phone identity; reminder synchronization shares that prefix. Backend and app update together, without old-format fallback or protocol negotiation. Configuration is private, excluded from backup and never logged; a saved address does not establish connectivity. The phone's existing WireGuard tunnel routes traffic; the app does not manage the VPN. Normal TLS certificate validation applies and redirects are rejected. Keep the existing nginx assistant location. Reminder delivery on the physical phone remains an acceptance checkpoint.
Leave Owner token blank when the server relies on WireGuard-only access. A blank token omits Authorization entirely; a supplied token must match the server and contain32–512 visible ASCII characters. The server still enforces bearer authentication whenever configured.

## Record directly on the phone

Open Record and tap Start recording. Grant microphone permission, then tap Start recording again. Allow notifications if you want the Stop action in the notification drawer. Once started from the visible app, recording continues through a microphone foreground service when switching apps or turning off the screen. Stop from Record or the ongoing notification to save.

The Inbox lists local recordings with date, duration, and size. Play them locally or use Share audio to explicitly send a recording to an app of your choice. Files remain in private application storage and are excluded from backup; uninstalling the app removes them. Nothing is automatically sent to Google or the configured server.

Audio is 16 kHz, mono, 16-bit PCM WAV (roughly 1.9 MB/minute). Completed recordings are finalized atomically from `.wav.part` files. If the process is interrupted, the next Inbox load attempts to recover complete captured PCM frames, marks recovered notes, and preserves files it cannot repair. The service does not restart automatically after process death.

## Recording shortcut

Long-press the app icon and select **Record a note**, or open `agentix://record`. These open the visible recording screen and wait for your Record action; external intents never silently start the microphone.

To test the entry point from a computer:

```bash
nix develop .#android --command adb shell am start -a android.intent.action.VIEW -d agentix://record -p us.disasm.agentix
```

The APK also declares optional `actions.intent.OPEN_APP_FEATURE` metadata for its recording feature. This does not give Gemini access to custom Agentix commands. The owner confirmed that their phone's Gemini cannot invoke our custom tools; the assistant below operates independently of Gemini.

References: [Gemini Device assistance](https://support.google.com/gemini/answer/15235441), [App Actions setup](https://developer.android.com/develop/devices/assistant/get-started), [OPEN_APP_FEATURE](https://developer.android.com/reference/app-actions/built-in-intents/common/open-app-feature).

## Use Agentix as your Android assistant

Open the three-dot menu → **Agentix Assistant** and select **Choose default assistant**. On the Pixel, choose Agentix under **Settings → Apps → Default apps → Digital assistant app → Default digital assistant app** (wording varies by OS). This is a user choice; the APK does not change the default silently. No Play Store publication, root, Google developer registration, or API key is needed. The **Open assistant** link above Inbox opens the text/Talk screen directly.

Configure the phone's power-button or assistant gesture as desired. Invoking Agentix through the system opens its assistant screen and begins one speech turn when microphone permission is already granted and the phone is unlocked. First use requests permission and waits for a subsequent **Talk** action. **Open assistant** inside the app always waits for Talk. Choosing Agentix replaces the current default assistant; it does not inherit “Hey Google.”

For optional **Hey Agentix** activation, open three-dot menu → Agentix Assistant → **Start listening**. Grant microphone and notification permissions, then press Start again. Agentix must remain the default assistant. An ongoing notification discloses local microphone listening and has **Stop listening**; setup has the same Stop control. Say **Hey Agentix**, wait for the assistant screen, then speak your command. On a locked phone, unlock before speaking; conversation content is hidden until then. Capture, backend work and spoken replies pause the wake detector; it rearms when idle. The keyword audio stays in bounded memory and is neither recorded nor uploaded. Software listening uses more battery than Google's privileged built-in detector; physical accuracy, screen-off operation and battery impact still need phone acceptance. After reboot, force-stop, process death or a detector error, use Start listening again; there is no silent boot restart. See [wake-word acceptance](../specs/030-android-wake-word/quickstart.md).

In the conversation screen, **British, measured**, the installed offline voice picker and **Preview voice** control speech delivery without changing reply wording. Explicitly say/type **ask Gemini …** to open the installed Gemini text handler with only that question; Gemini may require pressing Send. This keeps Agentix as default and introduces no Gemini API key or automatic cloud fallback. Actual prompt prefill/conversation remains a phone check.

The Voice section also offers **Kokoro · bm_george** and **Kokoro · bm_daniel**, the requested British male stock voices. Select either and use **Preview voice**; replies use the same saved choice at a measured pace. Kokoro runs locally on arm64 phones using a bundled approximately295MB model, with additional private model/cache storage and a slower first initialization. The existing **Android voices** option retains its separate settings. Stop, voice changes and leaving the assistant cancel speech; wake listening waits for output cleanup. No backend deploy or runtime model download is needed. See [Kokoro verification and phone checklist](../specs/031-kokoro-voices/quickstart.md); audible quality and device synthesis/lifecycle acceptance remain unverified.

Talk uses Android's explicit **on-device** recognizer, available on Android 12+ where a compatible service and language model are installed. It never silently switches to a cloud recognizer. The device's current language is used. Missing recognition/language support and microphone conflicts produce visible errors; typed instructions remain available on older or unsupported devices. **Finish speaking** requests a final transcript; **Cancel**, losing focus, or leaving the activity cancels capture and rejects delayed results. A turn times out after 45 seconds, or 8 seconds after Finish speaking. Note recording and assistant recognition cannot acquire the microphone simultaneously.

Type an instruction and select **Send instruction**, or speak an instruction; final recognized speech uses the same tell boundary. With the backend disabled, no network call is made and the app reports not connected. With it enabled, the client durably stores an immutable request/conversation ID, instruction, IANA timezone and endpoint before sending it. HTTP/authentication/transport/malformed-response uncertainty retains that envelope. Use **Retry pending instruction** to check the same request; another instruction or endpoint is blocked until it resolves. The optional owner token may be added, removed or corrected for the same endpoint. **Stop waiting** stops the UI wait; a server change may still complete. There are no automatic retries. A definitive identity-matched reply is persisted atomically with removal of the pending envelope and recovered when the activity reopens. Explicitly repeat a resolved instruction only when you intend a new action.

**Speak replies offline** uses an installed TTS voice matching the device language that does not require a network connection. If no offline voice is available, the reply remains visible and the app explains the condition. Stop speaking cancels output. The app never downloads voice data automatically. Partial transcripts and drafts stay in activity memory. An enabled backend retains the pending final instruction and latest definitive reply in private backup-excluded preferences for recovery. They are not logged or saved as audio recordings. Uninstalling loses local state; do not uninstall to resolve a pending operation.

## One-off Android reminders

On Agentix Assistant, allow reminder notifications and alarm access, then explicitly enable reminders. A successful command distinguishes backend persistence from a schedule armed on this phone. Armed alarms can notify offline; remote changes await synchronization. Cancellation applied locally invalidates stale alarms, while a backend-only cancellation cannot recall an offline phone's cached alarm. Posted means Android accepted the notification, without proving the owner saw it.

Reminder synchronization uses native background jobs with backoff, plus app entry and assistant completion. Deadlines use local alarms independently of network jobs. Denied permissions, power management, idle quotas and force-stop can prevent timely delivery. See [setup, status, recovery and rollback](../specs/028-reminders/quickstart.md) before the real-phone checkpoint.

## Structure and extension points

- `core/`: Android-free advertisement parsing, endpoint validation, WAV encoding/recovery, assistant command/turn and durable retry state, and JVM tests.
- `app/.../assistant/`: default voice service/session, native recognition bridge, assistant activity/controller, offline TTS, and setup UI.
- `app/.../recording/`: microphone service, private audio store, playback, sharing, and Compose capture/Inbox screens.
- `app/.../device/`: Android BLE discovery. Add the eventual protocol transport here while keeping packet parsing in core.
- `app/.../settings/`: Android-private configuration persistence.
- `core/.../reminders/` and `app/.../reminders/`: reminder revision policy, private atomic journal, native alarm/notification adapters, permission UI and synchronization.
- `app/.../MainActivity.kt`: Compose shell and screens. Future assistant features should have their own packages and share only required services.
- `nix/`: APK derivation and hash-pinned Gradle dependency snapshot.
- `../specs/024-agentix-android/`: specification, plan, tasks, and hardware acceptance checklist.

## Update Gradle dependencies

After deliberately changing dependency versions, run from the repository root:

```bash
nix build .#agentix-android.mitmCache.updateScript --out-link result-android-update
./result-android-update
git add agentix-android/nix/deps.json
nix build .#agentix-android
```

The update script uses nixpkgs's Gradle dependency recorder, temporary storage, and a local recording proxy to generate `nix/deps.json`. Normal package builds replay only the pinned artifacts. Inspect the dependency diff before committing. Do not disable sandboxing or substitute a developer's mutable Gradle cache.

## Validation boundaries

Build status and physical-device results are recorded in `../specs/024-agentix-android/quickstart.md`. A successful APK build does not prove the owner's firmware works with the reverse-engineered protocol.

Next device milestone: inspect protocol version, then download one recording without deletion. Binding changes require a deliberate owner-approved step. The reference implementation's tested device was V95/protocol 10; the owner's unit has not yet been charged or inspected.
