# Development

A single `.exe` in Rust (egui). The engine is the `unwipe` library and knows nothing about the screen.

- Build: `cargo build --release`. It comes out at `target/release/unwipe.exe`.
- Test: `cargo test`. `tests/real.rs` uses the data of this PC and only runs with `-- --ignored`.
- Without a window: `unwipe.exe --scan report.txt` for the backup and `--disk disks.json` for the drives. Neither deletes anything.
- Pictures of the screens: `cargo run --release --features screenshots -- --screenshots folder --lang en`.

## Where to change things

| What | Where |
|---|---|
| Known programs | `RULES` in `src/catalog.rs` |
| Warnings | `src/warnings.rs` |
| Windows look | `KEYS` and `SHELLS` in `src/look.rs` |
| Backup format | `src/backup.rs` |
| Restore | `src/restore.rs`, its steps in `src/ui/guide.rs`, where the user stopped in `src/checkpoint.rs` |
| Programs winget cannot export | `KNOWN` in `src/lists.rs` |
| Caches | `caches` in `src/disk/rules.rs` |
| Generated folders | `regenerable` in `src/disk/scan.rs` |
| Protected folders | `vaults` and `untouchable` in `src/disk/rules.rs` |
| Deletion safeguards | `check_deletable` in `src/disk/delete.rs` |
| Windows settings | `SETTINGS` in `src/cleanup.rs` |
| Power plans and settings | `src/power.rs` |
| Programs that start with Windows | `src/startup.rs` |
| What only the user can fix (Hz, XMP, Resizable BAR) | `src/pc_check.rs` |
| Driver sources | `src/drivers.rs` |
| Window bar and borders | `src/frame.rs` |
| Screens | `src/ui.rs` and `src/ui/` |
| Colors and widgets | `src/style.rs` |
| Transitions | `src/motion.rs` |

The brand is just the name, drawn in `letters` in `src/style.rs` and in `assets/brand/unwipe.svg`. Change both together.

## Rules that must hold

- Nothing is deleted without going through `check_deletable` again, at that moment. A folder with an Unwipe backup inside never leaves.
- A canceled scan does not become a list. What the user told it to keep lives in `%USERPROFILE%\.unwipe\memory.json`.
- The manifest is written last. A folder without a manifest is an incomplete backup.
- Restoring never deletes: whatever already existed is renamed.
- The scan neither measures nor opens the "Keys and access" category.
- The administrator side (`--elevated`) takes only setting names from `src/cleanup.rs` and ids from `src/startup.rs`, never keys or commands.
- `--elevated-drivers` takes only update ids, and asks Windows Update for them again before installing.
- A driver is downloaded only from the maker's own address, over https, and is opened only with the maker's signature. The app never installs a BIOS.
- Drivers are searched only when the user clicks, and only the models of the parts leave the PC.
- A performance setting needs a measurable gain or documentation behind it. If it lowers protection, it says so and is never ticked by itself.
- For `hosts`, the administrator side redoes the calculation and only adds the lines the user saw on screen.
- Whatever goes into `install.cmd` passes through `code` in `src/lists.rs`: a package name never becomes a command.
- A file name that usually holds secrets never goes to the AI (`ai::forbidden`).
- Transitions stay under 200 ms, never hold back a click, and stop moving things when Windows has animations turned off.

## Languages

The key is the English text itself, inside `t("...")` or `tf("...")`, and the translations live in `locales/*.tsv`, as key, tab, translation.
The test `every_text_exists_in_every_language` reports what is missing or unused, and `UNWIPE_KEYS=file` writes the list of keys.
A new language takes one `.tsv` and one line in `src/language.rs`.

## Tests that do not run by themselves

- `asks_the_real_sources` and `downloads_the_real_installers` (`UNWIPE_MAKER=Intel`, `AMD` or `NVIDIA`), in `src/drivers.rs`, use the internet. The NVIDIA one downloads about 1 GB.
- `tests/ai.rs` talks to the installed AIs using made-up data (`UNWIPE_AI=Claude`).
- `rehearsal_on_a_clean_windows`, in `src/ui/guide.rs`, clicks through the whole restore. Only in Windows Sandbox, with internet, and with `winget.json` and `unwipe.exe` in `C:\t`.
- `tests/sandbox.rs` really changes Windows. Only in Windows Sandbox, with `UNWIPE_EXE` pointing to the app. The driver test needs internet: it creates fake devices and installs real drivers from Windows Update for them.

The Sora font (`assets/fonts/`) is free, under the OFL license.
