# Unwipe

**English** · [Português](README.pt-BR.md) · [Español](README.es.md)

Format Windows without losing what matters. Unwipe scans your PC, shows what is worth keeping, saves it encrypted and puts it back on the new Windows, step by step.

One `.exe`, no installer, no account, no telemetry. The backup goes only where you choose.

![List of what Unwipe found, with AI tools and browsers ticked](docs/en/2-list.png)

## What it saves

| | |
|---|---|
| **AI tools** | Chats, memory, skills and settings of Claude, Codex, Cursor, Gemini, OpenCode, Windsurf, LM Studio and others |
| **Browsers** | Entire profiles of Chrome, Edge, Brave, Firefox, Vivaldi and Opera |
| **Look** | Wallpaper, icon positions, taskbar, colors, monitors, Windhawk, Rainmeter, PowerToys |
| **Programs** | The list with versions, reinstalled through winget, plus VS Code extensions and global npm packages |
| **Settings** | PATH, variables, scheduled tasks, `hosts`, terminal, Git, OBS, Blender and more |
| **Files** | Documents, Desktop, other personal folders, game saves and any folder you add |

AI tools, browsers and look come ticked. The rest is up to you.

## How to use

**Before formatting**

1. Open Unwipe and tick what you want in **Save**.
2. Choose the destination: another drive, a USB stick, your Google Drive folder, or a cloud set up in [rclone](https://rclone.org).
3. Click **Review and save**, read the warnings and create a password. Keep it outside this PC: without it, nobody opens the backup.
4. In **Restore**, bring it back to a separate folder and check that everything is there.

![Warnings and password before saving](docs/en/5-before-saving.png)

**On the new Windows**

1. Open the `Unwipe.exe` that was saved inside the backup folder.
2. Choose **Restore**, point to the backup and enter the password.
3. Follow the five steps. If you restart halfway, it continues where you stopped.

![The five restore steps, with the programs still missing](docs/en/14-guide.png)

Restoring never deletes: whatever already exists is renamed.

## It also helps with

**Free up space.** Finds caches, builds, stopped projects and large files, and explains why each one can go. Nothing leaves without your confirmation.

![Disk space split into can delete, review and don't touch](docs/en/12-space.png)

**Quiet Windows.** Turns off ads, suggestions and optional data collection. Every setting can be undone, and Defender, Windows Update and the Store stay intact.

![Windows settings that can be turned off](docs/en/10-clean.png)

**Get the most out of the PC.** For those who play competitively: power plan, Game Mode, low latency in windowed games, USB and PCI Express always awake, programs that start with Windows. It also points out what no setting fixes, such as a 240 Hz monitor running at 60 or memory without XMP. Turning off Memory integrity is there too, never ticked for you, with what you lose by doing it.

![Performance settings for games](docs/en/18-performance.png)

**Drivers.** Looks for newer ones in Windows Update and on the makers' sites (NVIDIA, AMD and Intel), and checks the digital signature of what it downloads. Nothing is installed without your click. The sites receive only the models of your parts.

![Drivers found, with the installed version and the new one](docs/en/19-drivers.png)

**Ask an AI.** Optional. Uses the Claude Code, Codex, Gemini or OpenCode you already have. By default it sees only names, folders and sizes, and you see the text before it is sent.

## Know before you format

- **Chrome, Edge, Brave and other Chromium browsers:** favorites, history and extension data are saved, but Windows ties passwords and logins to the current installation. Turn on sync or export the passwords first. Firefox passwords come back with the profile.
- **Programs:** what winget does not have shows up with a link or a search, for you to install.
- **AI chats:** they are tied to folder paths. Create the Windows user with the same name.
- **Tested on Windows 11**, including a full restore in Windows Sandbox with sample data.

## Build

You need [Rust](https://rustup.rs) with the MSVC toolchain, on Windows.

```powershell
cargo build --release
```

The program comes out at `target\release\unwipe.exe`.

Command-line examples, which only read and never delete:

```powershell
unwipe.exe --scan report.txt
unwipe.exe --disk disks.json
unwipe.exe --lang es
```

The first writes what would go into the backup, the second what takes up space, and the third opens the app in Spanish. The app speaks English, Portuguese, Spanish, French, German, Russian, Chinese and Japanese.

Code notes: [docs/development.md](docs/development.md).

## Without Unwipe

The backup uses open formats: [age](https://age-encryption.org), zstd and tar. The `README.txt` inside it shows how to open everything without this app.

## License

[MIT](LICENSE). The Sora font, in `assets/fonts/`, is under the [OFL](assets/fonts/OFL.txt).
