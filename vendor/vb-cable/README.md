# VB-CABLE (official package bundled in VoiceChanger)

This directory contains the official VB-CABLE package, **without any modification**:

- File: `VBCABLE_Driver_Pack46.zip`
- Source: https://vb-audio.com/Cable/ (direct download at `https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack46.zip`)
- Version: Pack46 (November 2026)
- SHA-256: `bc44e8974191a5a2427d6c979e2dab08dbb09925f3f435dfa2f0ba3e45b6eb90`
- Author: VB-Audio Software (Vincent Burel) — https://www.vb-cable.com

## License and attribution

VB-CABLE is **donationware** from VB-Audio. All files remain the property of
the author, according to the EULA in `readme.txt` inside the zip and the page
https://vb-audio.com/Services/licensing.htm (section "VB-CABLE Distribution with another product").

Summary of what we do here to respect the license:

1. The package is distributed **AS IS**, embedded byte for byte in `crates/vc-cable` (the
   binary is assembled with `include_bytes!` from this file). Nothing is
   repackaged or modified.
2. Visible attribution in the app and docs: origin **www.vb-cable.com** and a notice that it
   is **donationware**; link to donate/buy a license:
   https://shop.vb-audio.com/en/win-apps/11-vb-cable.html
3. Installation is **always started by the user** in the app: we extract the
   official package to a temporary folder and run the **official** setup
   (`VBCABLE_Setup_x64.exe` / `VBCABLE_Setup.exe`) with its own window, elevated via
   UAC. We do not install silently or modify the installer (the package's
   `readme.txt` makes integration into another installation procedure conditional on
   an agreement with the author; the licensing page mentions
   silent installation permitted under the donationware model — we take the
   more conservative path of the two).
4. In a professional environment (companies/institutions with users who do not
   contribute), the distributor must buy volume licenses from VB-Audio.
5. The additional VB-CABLE A+B and C+D packages **may not** be distributed or
   embedded.
6. If you want 100% silent installation in the future, the path is to contact
   VB-Audio through its ambassador/affiliate program or obtain the author's agreement.

After installing, Windows usually asks for a **restart** to finish the driver.
