![Skyward Recovery](assets/hero.jpg)

# Skyward

English | [简体中文](README.zh-CN.md)

Skyward is a recovery written in Rust, from scratch.

> ### PJH110 unofficial fork
>
> This repository is an unofficial fork of
> [kirklin/skyward](https://github.com/kirklin/skyward) that adds support for the
> OPPO Reno 11 5G (PJH110, MediaTek Dimensity 8200 / MT6896, ColorOS 16 / Android 16).
> It is not affiliated with or endorsed by the upstream author.
>
> - **Experimental**: tested on PJH110 with a ColorOS 16 based 6.12 kernel and an
>   unlocked bootloader. Flashing a custom `vendor_boot` image can brick the phone
>   or erase all data — use at your own risk.
> - PJH110 has no standalone `recovery.img` in its OTA package: its recovery ramdisk
>   is the `recovery` fragment (type 2) of `vendor_boot.img`. `skyward-pack` detects
>   vendor_boot v4, rebuilds only the recovery fragment and keeps the platform
>   fragment, dtb, bootconfig and AVB footer format.
> - Do not flash a PJH110 image to other models or reuse it across different system
>   builds without rebuilding from that build's own stock `vendor_boot.img`; the
>   platform fragment (kernel modules, fstab, dtb) has to match the system.
> - Stock reference files, extracted firmware and OTA images are not included in this
>   repository; extract them from your own firmware. See `devices/pjh110/README.md`.
> - The PJH110 recovery build adds backlight-only fake sleep (`backlight_sleep`), root
>   adb properties, a Trustonic `mcDriverDaemon` service for KeyMint/Gatekeeper data
>   decryption, and an auto-detecting binder parcel header (`RECO` / `SYST`). The
>   upstream CI workflow builds the `devices/*.toml` entries that carry a `[stock]`
>   package; `devices/pjh110.toml` has no `[stock]` package URL, so CI skips it and the
>   PJH110 image is built locally from the phone's own stock `vendor_boot.img`.
> - Building `skyward-pack` on Windows needs WSL/Linux because the host crates use
>   Unix APIs; Android builds need NDK r29 and the Rust toolchain in
>   `rust-toolchain.toml`. For a 64 MiB `vendor_boot` partition the full MiSans
>   typeface may not fit; subset it or omit unused glyphs when packing.

<p align="center">
  <img src="assets/home.png" width="30%" alt="Home">
  <img src="assets/settings-dark.png" width="30%" alt="Settings in dark mode">
  <img src="assets/time-zone.png" width="30%" alt="Time zone">
</p>

## Features

### Dual boot

![One phone holds two systems](slides/en/out/01-dual-boot.png)

![A switch rewrites only two partitions](slides/en/out/02-dual-boot-partitions.png)

How a second system is packaged and started is in
[How dual boot works](#how-dual-boot-works).

### Decryption

![Decrypt data with the screen lock](slides/en/out/03-decrypt.png)

### Installing

![Four kinds of packages from three places](slides/en/out/04-install.png)

Install scripts get `7za` and `zstd`, which ROMs with a super image compressed by
zstd use to flash it, and an `unzip` whose `-p` streams the image as it reads it.
They also get `avbctl` and `resetprop`, to turn off verified boot's checks and to
read and set properties.

A partition image is told by what it holds. Images of boot, init_boot,
vendor_boot, recovery, dtbo, vbmeta and of a whole super each go to their own
partition. One that holds an erofs, ext4 or f2fs filesystem goes to any logical
partition the running slot has in super, which is first made as large as the
image, as fastbootd makes it. An image that tells nothing of itself goes to the
partition its file is named after, as `modem.img` goes to modem, where the phone
has that partition in both slots or as a logical one in super. The name is read
up to its first dot and without a slot's suffix, so `system_a.sparse.img` is
named after system. An image adb sideload sends has no file name: where what it
holds does not tell its partition, the page lists every partition it can go to,
and it goes to the one you choose. The page shows the room each partition has
for the image, and a partition the image does not fit in can't be chosen. An
image in the sparse format is expanded as it is written. While a system update
waits to be merged, super and the logical partitions in it are not flashed.

### Online updates

![Update the system and Skyward online](slides/en/out/05-updates.png)

### Backup and restore

![Back up the system, apps, photos and IMEI](slides/en/out/06-backup.png)

### File manager

![Manage the phone's files in Skyward](slides/en/out/07-files.png)

### Terminal

![Run a root shell right on the phone](slides/en/out/08-terminal.png)

### Connecting a computer

![Move files and flash partitions over USB](slides/en/out/09-computer.png)

### Wiping data

![Every choice says what it wipes](slides/en/out/10-wipe.png)

### Replacing the stock recovery

![Skyward does what the system asks](slides/en/out/11-requests.png)

### Search

![Type a few letters to find a feature](slides/en/out/12-search.png)

### Advanced

![When something breaks, fix it here first](slides/en/out/13-tools.png)

### About phone

![Check battery health and charge cycles](slides/en/out/14-specs.png)

### Other features

- Reboot to system, recovery, fastboot, bootloader or EDL, and switch slots
- Light and dark themes
- 15 languages: 简体中文, 繁體中文, English, Türkçe, Русский, Українська, Español,
  Português (Brasil), Bahasa Indonesia, Tiếng Việt, Deutsch, Français, Italiano,
  Polski and 日本語. Skyward starts in the system's language where it speaks it,
  and in English otherwise

### Without a system

![Skyward starts even without a system](slides/en/out/15-no-system.png)

## Supported devices

| Device | Codename | Tested system version |
| --- | --- | --- |
| OPPO Reno 11 5G (unofficial fork) | `PJH110` | ColorOS 16 (Android 16, local build) |

## Installing Skyward

Skyward needs an unlocked bootloader. This fork has no prebuilt releases: build
`skyward-pjh110.img` from the phone's own stock `vendor_boot.img` as described
under Building, then flash the whole `vendor_boot` partition with the phone in
fastboot mode:

```sh
fastboot flash vendor_boot skyward-pjh110.img
fastboot reboot recovery
```

adb in Skyward is a root shell that needs no authorization on the phone: anyone
with the phone and a cable can reach its storage while it is in recovery. **adb
debugging** in Settings turns it off, and it stays off across restarts until it is
turned on again; `adb sideload`, file transfer and fastboot work either way.

## How dual boot works

Skyward installs a second system beside the one in the phone's own partitions,
whether that is the stock system or a custom ROM, and switches between them from **Dual boot**
on its home page. The second system's root is a file in the data partition that the
filesystem may neither move nor delete, read and written through the partition
itself; the boot images of both systems are kept in another such file. A switch
writes only the boot and init_boot partitions of the slot that starts next, and
keeps each step on /metadata first, so a switch cut off by a loss of power is
finished when Skyward next starts. vendor_boot, dtbo, recovery, vbmeta, the firmware
and super stay as they are, and the second system starts with the installed
system's vendor_boot and dtbo.

Before anything else writes the boot partitions, Skyward puts the installed system's
boot images back: an install, a slot switch, fastboot, a factory reset, and a backup
or restore of the boot partitions. The second system waits while a system update is
still to be merged, and backups of the data partition leave it out.

A second system installs from a zip on the Install page, as any other package does:

| File | What it holds |
| --- | --- |
| `system.toml` | `id`, `name`, `version` and `filesystem`; `init`, the program the root starts with, `/sbin/init` unless given; `minimum`, the least room the root takes, in bytes |
| `boot.img` | The kernel the bootloader starts |
| `rootfs.img` | The root filesystem's image, of the `filesystem` named |
| `init_boot.img` | Only for a system with a first ramdisk of its own |

A system without an init_boot image of its own starts from one Skyward makes. Its
program loads the installed system's first-stage kernel modules the way that
system's first stage loads them, with their soft dependencies and the settings the
kernel command line gives them, finds the root in the data partition, mounts it and
starts `init` there. If anything stops it, it brings Skyward up, as a failed start
of the installed system ends in the recovery: it leaves the reason in misc, unpacks
the ramdisk of the slot's recovery partition over its own, as the kernel unpacks it
when the bootloader starts the recovery, and hands over to Skyward's first program,
so Skyward comes up however the bootloader treats a restart. Skyward shows why, and
the second system still starts next until the user switches on Dual boot. A start
that stops moving restarts into the recovery instead, and a phone restarted before
the hand-over finds the same request in misc at its next start, which brings
Skyward up before anything else. Where Skyward comes up neither way, the phone stays
where it stopped, and never starts the same again and again. A system with a first
ramdisk of its own finds Skyward's program at `/skyward/map`, which lays the root
out as a block device and prints its node. Each switch to the second system writes
its init_boot image with the program of the Skyward that switches, so an updated
Skyward starts it with the new program.

A running system switches by writing `boot-recovery` with
`--switch_system=installed`, or `--switch_system=` and the second system's `id`, to
misc, and restarting into recovery. Where the bootloader starts the slot again, as
some phones can with a USB cable in, Skyward's program finds the request in misc
at the next start and brings Skyward up before anything else.

## Building

Skyward builds with the version of Rust that `rust-toolchain.toml` names, with its
`aarch64-linux-android` target, the Android NDK r29 and
[cargo-ndk](https://github.com/bbqsrc/cargo-ndk). The recovery service is built for
the phone, and the packer for the computer:

```sh
cargo ndk -t arm64-v8a --platform 30 build --release -p skyward
cargo build --release -p skyward-pack
```

The second system's first program runs before any library is there to load, so it
is built as a static program:

```sh
RUSTFLAGS="-C target-feature=+crt-static" cargo ndk -t arm64-v8a --platform 30 build --release -p skyward-system-init --target-dir target/system-init
```

PJH110 has no standalone recovery image in its OTA package and no `[stock]`
package entry in its device configuration: copy the phone's stock
`vendor_boot.img` (the whole 64 MiB partition) to
`target/stock/pjh110/vendor_boot.img` and build the whole vendor_boot image on
top of it. The packer rebuilds the recovery fragment inside it and keeps the
platform fragment, dtb, bootconfig and AVB footer format:

```sh
target/release/skyward-pack recovery \
  --stock target/stock/pjh110/vendor_boot.img \
  --binary target/aarch64-linux-android/release/skyward \
  --system-init target/system-init/aarch64-linux-android/release/system-init \
  --config devices/pjh110.toml \
  --font resources/fonts/MiSansVF.ttf \
  --mono resources/fonts/KirkMono-Regular.ttf \
  --mono-license resources/fonts/KirkMono-OFL.txt \
  --isolate-usb --display-test \
  --out target/skyward-pjh110.img
```

Tests and lints run on the computer; what runs only on the phone is linted for it:

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo ndk -t arm64-v8a --platform 30 clippy --workspace --all-targets -- -D warnings
```

The tests whose names start with `on_the_phone` make filesystems, mount them and
set encryption keys, which only a phone does. With a phone in Skyward attached over
adb, its data partition open, `cargo ndk` pushes each test program to the phone and
runs it there, one test at a time:

```sh
cargo ndk -t arm64-v8a --platform 30 test -p skyward -p skyward-block -p skyward-files -p skyward-install -p skyward-mtp -p skyward-vab on_the_phone -- --test-threads=1
```

`skyward-preview` draws the pages on the computer, as PNG files, without a phone:
each page whole, as a long screenshot shows it, in the states it can be in, and the
screen at moments of touches and motion. `--lang` picks the language by a locale
such as `en` or `zh-TW`:

```sh
cargo run --release -p skyward-preview -- target/preview --lang en
```

### Translations

Each language's texts are one file in `crates/skyward-ui/locales`, named by its
locale: `tr.toml`, `pt-BR.toml`. `en.toml` is the reference, with a comment on
where each text shows. The build reads every file and stops on a text that is
missing, or that names a value in braces the English text does not.

To correct a translation, change its text in the language's file. To check how it
looks, draw the pages in that language with `skyward-preview --lang`. With each
page, it says which texts did not fit their place: `cut short in` for a text that
ends in an ellipsis, `set at 80% in` for a label set smaller to fit its key, button
or slider, `past the edge in` for a text that runs off the screen, and `overlap in`
for two texts that run into each other.

## License

[AGPL-3.0-or-later](LICENSE)
