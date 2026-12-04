# Privacy

Version 1, December 4, 2026.

Diskobra runs on your Mac. The author receives no data from it.

- **No telemetry.** The app has no analytics, no crash reports and no update check.
- **No network connections** except to the SSH hosts that you add. For these it starts the `ssh` program of macOS, with your `~/.ssh/config`. The measurements of a remote disk come only to your Mac.
- **Apps view.** To find the files of an app, Diskobra reads the signature and the property lists of your apps, the launch items, the start of crash reports and the installer records of macOS (`pkgutil`).
- **Duplicates view.** To compare files, Diskobra reads their content. It does not keep it.
- **Scans stay in memory.** The file list of a scan is not saved to disk.
- **Local log.** The app writes JSON lines about scans, SSH connections and removals (event, path or host, result, reason, time) to `~/Library/Logs/Diskobra/diskobra.jsonl`. The folder is private to your user (mode 700) and the file has mode 600. At 5 MB the file becomes `diskobra.old.jsonl`, and the previous old file is replaced. You can delete these files at any time. The log never leaves your Mac.
- **Saved settings.** The app saves the list of the SSH hosts that you added (the text that you typed, for example `pi@raspberrypi.local`) and the appearance that you selected (colors, switches and theme). The eframe library stores it in `app.ron` in a Diskobra folder of your user data (`~/Library/Application Support`). eframe also saves the size and position of the window. The app keeps no passwords or keys.
