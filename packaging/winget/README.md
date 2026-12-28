# winget manifests

VoiceChanger is packaged for [Windows Package Manager (winget)](https://learn.microsoft.com/windows/package-manager/)
as **`CowJuice69.VoiceChanger`** using the Inno Setup installer (`VoiceChanger-Setup-<version>.exe`).

The manifests are generated automatically by the `Release` workflow with
`scripts/winget_manifest.py` and attached to the GitHub release as
`VoiceChanger-winget-<version>.zip` (three YAML files, schema 1.10.0):

- `CowJuice69.VoiceChanger.yaml` — version manifest
- `CowJuice69.VoiceChanger.installer.yaml` — installer (`inno`, x64, `Scope: user`, URL + SHA-256)
- `CowJuice69.VoiceChanger.locale.en-US.yaml` — default locale

The script can also be run locally from a downloaded Setup exe:

```powershell
python scripts\winget_manifest.py --version 0.7.0-beta.4 `
  --setup dist\VoiceChanger-Setup-0.7.0-beta.4.exe `
  --out packaging\winget\0.7.0-beta.4 `
  --zip dist\VoiceChanger-winget-0.7.0-beta.4.zip
```

## Submitting to winget-pkgs (one-time, then per version)

1. Get the manifests (`VoiceChanger-winget-<version>.zip` from the release, or run the script).
2. Fork [`microsoft/winget-pkgs`](https://github.com/microsoft/winget-pkgs) and create the folder
   `manifests/c/CowJuice69/VoiceChanger/<version>/` with the three YAML files.
3. Validate locally (Windows Package Manager / `wingetcreate` installed):

   ```powershell
   winget validate --manifest manifests\c\CowJuice69\VoiceChanger\<version>
   winget install --manifest manifests\c\CowJuice69\VoiceChanger\<version>
   ```

4. Open a pull request to `microsoft/winget-pkgs` with the title
   `Add CowJuice69.VoiceChanger version <version>` (or `New package: CowJuice69.VoiceChanger version <version>`
   for the first one) and the standard validation checklist.
5. For later versions, run `wingetcreate update CowJuice69.VoiceChanger --version <version> --urls <setup url> --submit`
   or copy the generated folder into a new PR.

Notes:

- The manifests describe the **per-user Inno Setup installer** (no admin rights, Start Menu shortcut,
  uninstaller), which installs under `%LOCALAPPDATA%\Programs\VoiceChanger`; the in-app auto-updater works
  there because the folder is writable.
- winget-pkgs may be strict about pre-release versions; if the beta is rejected, submit once a stable
  version (>= 1.0.0) is published. The generated files are still useful for local testing with
  `winget install --manifest`.
- The package URL/SHA-256 always point at the immutable GitHub release asset; never edit a published release.
