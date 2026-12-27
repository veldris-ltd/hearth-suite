# Hearth Suite Windows test programme

This guide is for people testing Hearth Suite test and beta builds on Windows 11. It covers installing
the test certificate and the app, taking an update, reporting a bug with a diagnostics file, and leaving
the programme. You need nothing else to take part.

Maintainers building the installers should use `docs/contributing/windows-build.md` instead.

## Before you start

- **Use test data only.** Test builds can lose work. Never put real letters, records or contacts into
  a test build, and never reuse its recovery words for anything.
- **Use a spare machine or a virtual machine** running Windows 11 version 23H2 or later, x64. You need
  administrator rights to install the certificate and the app.
- **Hearth Suite works offline.** Apart from the update check on beta builds, it makes no network
  connection. You can test with the network disconnected.

## 1. Trust the test certificate

Test builds are signed with the Veldris test certificate, which Windows does not trust by default.
The programme lead sends you `hearth-test-signing.cer`. Install it **on the test machine only**, from
PowerShell opened with **Run as administrator**, in the folder that holds the file:

```powershell
Import-Certificate -FilePath .\hearth-test-signing.cer -CertStoreLocation Cert:\LocalMachine\Root
Import-Certificate -FilePath .\hearth-test-signing.cer -CertStoreLocation Cert:\LocalMachine\TrustedPublisher
```

When you install Hearth Suite, the Windows permission prompt should name **Veldris Ltd Hearth Suite
Test Signing** as the publisher. If it says "Unknown publisher", stop and tell the programme lead.

## 2. Install Hearth Suite

1. The programme lead sends you the installer, `Hearth Suite_<version>_x64_en-US.msi`, and its
   checksum file ending in `.sha256`.
2. Check the file arrived intact. In PowerShell, in the download folder:

   ```powershell
   (Get-FileHash ".\Hearth Suite_<version>_x64_en-US.msi" -Algorithm SHA256).Hash.ToLower()
   Get-Content ".\Hearth Suite_<version>_x64_en-US.msi.sha256"
   ```

   The two values must be identical. If they differ, delete the file and ask for it again.

3. Double-click the `.msi` and follow the installer. To install without prompts instead, use an
   administrator PowerShell:

   ```powershell
   msiexec /i ".\Hearth Suite_<version>_x64_en-US.msi" /qn /l*v install.log
   ```

4. Start **Hearth Suite** from the Start menu. Go through the welcome screens and write down the 24
   recovery words on paper (test words only, see above). Tick the box and choose **Enter Hearth Suite**.

## 3. Take an update

Beta builds check the beta update channel each time they start. When a newer build is available,
Hearth Suite shows a **Verified update** panel with three checks:

| Check           | What it proves                                                     |
| --------------- | ------------------------------------------------------------------ |
| Signed metadata | The release list is signed by the Hearth Suite beta release key.   |
| Artifact hash   | The downloaded installer is byte for byte the one that was signed. |
| Signature       | The installer carries the release signature.                       |

Install the update only when all three checks pass. Hearth Suite restarts into the new build. Open
**Help** (the **?** button at the bottom of the left rail), choose **About Hearth Suite** and confirm
the **Version** line shows the new number.

If any check fails, do not install. Report it as a bug (section 4) with the area **Install, uninstall
or update**.

## 4. Report a bug

1. Note what you did, what you expected and what happened, while it is fresh.
2. Open **Help** (the **?** button), then choose **Export diagnostics…** under **About and support**.
3. Windows asks where to save `hearth-diagnostics-<version>.zip`. Pick a folder you can find, such as
   your Desktop, and choose **Save**. Help confirms where it saved the file.
4. Open a new issue in the Hearth Suite repository on GitHub
   (<https://github.com/veldris-ltd/hearth-suite/issues/new/choose>), choose **Windows test build**,
   fill in each field and drag the diagnostics file into the **Diagnostics file** box.

Issues on that repository are public. The diagnostics file is designed to be safe to share (section
5), but open it first if you want to check, and never attach screenshots that show real data.

For a security problem, do not open an issue: follow `SECURITY.md` to report it privately.

## 5. What the diagnostics file contains

The file is made on your computer, only when you choose **Export diagnostics…**, and is saved only
where you choose. Hearth Suite never sends it anywhere. It is an ordinary ZIP file that you can open
in File Explorer. It holds four files:

| File              | Contents                                                                                                                                                                                                          |
| ----------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `README.txt`      | A summary of this table.                                                                                                                                                                                          |
| `manifest.json`   | Hearth Suite version, commit and update channel; Windows edition and build number; WebView2 version; total memory and CPU threads; the on-device AI model tier; whether a local AI model is installed, and its hash. |
| `files.json`      | The name and size of each file in the Hearth Suite data folder (`%APPDATA%\Hearth`). The contents of those files are not included.                                                                                |
| `logs/hearth.log` | The local event log (below).                                                                                                                                                                                      |

**The local event log** lives in `%APPDATA%\Hearth\logs`. It records only these fixed events, each
with a timestamp:

- the app started, and its version;
- an update check finished: up to date, update available, or failed;
- an update install finished: succeeded or failed;
- restoring from a recovery phrase finished: succeeded or failed;
- a diagnostics export finished: saved, cancelled or failed;
- a feature reported an error, with the internal name of the feature (for example `list_documents`)
  and nothing else: not its input and not the error text.

The log is capped at two files of 256 KiB each; the oldest entries are dropped first. Every entry
passes a redaction check before it is written, and again when the diagnostics file is made.

**The diagnostics file never contains** your documents, sheets, records, calendars or contacts; any
Bundle; your recovery words; your identity key or any other key. Automated tests check this against a
profile seeded with known secrets on every change (acceptance criterion AC-WIN-7).

To clear the log, close Hearth Suite and delete the `%APPDATA%\Hearth\logs` folder.

## 6. Known issues

Check this list before reporting. The programme status tracks each one.

- **Writer and Sheets do not keep your work after you close them**, even though Writer says "saved on
  this device". This is a known launch blocker; please do not report it again.
- **Your recovery words appear only during setup.** Settings > Recovery shows them again on request,
  after a warning. Hearth Suite does not keep them in memory between those times.
- **If Windows Credential Manager loses the Hearth Suite entry** (for example after a profile reset),
  Hearth Suite cannot unlock your identity and says so. Restore it with your 24 recovery words.
- **Ember's model comes as a separate download on Windows.** The model file (about 2.4 GB) is too
  large for the installer. Download the `hearth-suite-ember-model-…` artefact from the same build,
  then copy `Phi-3-mini-4k-instruct-q4.gguf`, `models.lock` and the two `LICENSE-` files into
  `%APPDATA%\Hearth\models` and restart Hearth Suite. Without them, Ember says the model is not
  installed. Ember needs at least 6 GB of free memory and says so if there is less.
- **Ember can take 20 seconds or more to start answering** about a long document on a 4-core
  machine. Please note how long it took when you report this.
- **Test builds that are not beta builds log a failed update check** on every start, because they
  have no update channel. This is expected.

## 6a. Check Ember offline (AC-AI-8, EV-7)

1. Install the model as in Known issues, then restart Hearth Suite.
2. Turn off Wi-Fi and unplug the network cable (or disable the adapter in Settings > Network &
   internet).
3. Open Writer, paste a page of text, open Ember and choose **Summarise**.
4. Time from pressing the button to the first words appearing, and to the end of the reply. Note
   both, with the PC's processor and memory, in the test report.
5. The reply's footer reads "Generated on this device · Phi-3-mini-4k-instruct Q4".

## 7. Leave the programme

1. Uninstall Hearth Suite from **Settings > Apps > Installed apps**, or from an administrator
   PowerShell:

   ```powershell
   msiexec /x ".\Hearth Suite_<version>_x64_en-US.msi" /qn
   ```

2. Delete your test data, which the uninstaller keeps:

   ```powershell
   Remove-Item -Recurse -Force "$env:APPDATA\Hearth", "$env:LOCALAPPDATA\io.veldris.hearthsuite"
   ```

3. Remove the test certificate, from an administrator PowerShell:

   ```powershell
   Get-ChildItem Cert:\LocalMachine\Root, Cert:\LocalMachine\TrustedPublisher |
     Where-Object Subject -like "CN=Veldris Ltd Hearth Suite Test Signing*" | Remove-Item
   ```

---

Hearth Suite is developed by Veldris Ltd, registered in England and Wales, company number 17366869,
Two Snowhill, Birmingham, B4 6WR. Contact: hello@veldris.io.
