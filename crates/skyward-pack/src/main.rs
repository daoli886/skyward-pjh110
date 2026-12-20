use anyhow::{ensure, Context, Result};
use clap::{Parser, Subcommand};
use sha2::{Digest, Sha256};
use skyward_config::ramdisk as paths;
use std::io::Write;
use std::path::{Path, PathBuf};

mod avb;
mod described;
mod vendor_boot;

use skyward_bootimg::{BootImage, Ramdisk};

/// Builds Skyward recovery images from a device's own stock images.
#[derive(Parser)]
#[command(name = "skyward-pack")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Print an image's header and the files in its ramdisk.
    List { image: PathBuf },
    /// Write one ramdisk file to stdout.
    Cat { image: PathBuf, path: String },
    /// Unpack and pack an image's ramdisk unchanged, to check that a rebuilt
    /// archive keeps every entry.
    Repack { image: PathBuf, out: PathBuf },
    /// Join a kernel and another image's ramdisk into one boot image.
    Boot {
        /// Image holding the kernel (the device's boot partition).
        #[arg(long)]
        kernel: PathBuf,
        /// Image holding the ramdisk.
        #[arg(long)]
        ramdisk: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Build a Skyward recovery image on top of the device's stock recovery:
    /// its init, adbd, SELinux policy and libraries stay, the recovery
    /// service becomes Skyward. The image fills the whole partition and ends
    /// in an unsigned AVB footer of its own.
    Recovery {
        /// The device's stock recovery image: the whole partition, as the
        /// phone or a full update package holds it, ending in its AVB footer.
        #[arg(long)]
        stock: PathBuf,
        /// Skyward built for the device (aarch64-linux-android).
        #[arg(long)]
        binary: PathBuf,
        /// The first program of a system installed beside the installed
        /// one, skyward-system-init built for the device and linked
        /// statically.
        #[arg(long)]
        system_init: PathBuf,
        /// The device configuration, devices/<codename>.toml.
        #[arg(long)]
        config: PathBuf,
        /// The UI typeface.
        #[arg(long)]
        font: PathBuf,
        /// The terminal's monospaced typeface.
        #[arg(long)]
        mono: PathBuf,
        /// The monospaced typeface's licence, which goes with it.
        #[arg(long)]
        mono_license: PathBuf,
        /// Isolate the stock USB stack for bring-up: leave out Skyward's
        /// mtp.rc, disable OPPO's phoenix_recovery helper, remove critical
        /// and reboot_on_failure from the recovery services, and keep adbd
        /// as root on adb through prop.default.
        #[arg(long)]
        isolate_usb: bool,
        /// Display bring-up: write 2048 to the OPPO/MediaTek backlight nodes
        /// in init.recovery.<platform>.rc's on boot block before the UI
        /// starts.
        #[arg(long)]
        display_test: bool,
        #[arg(long)]
        out: PathBuf,
    },
    /// Print the stock build a device's recovery is made on, as lines of
    /// name=value: its version, where its full update package is, and the
    /// SHA-256 of the recovery partition in that package. Given somewhere
    /// to write it, also take that partition out of the package on its
    /// server, reading only what the partition takes, and write it there
    /// once its SHA-256 is that one.
    Stock {
        /// The device configuration, devices/<codename>.toml.
        #[arg(long)]
        config: PathBuf,
        /// Where to write the stock recovery image.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Take what a device's own partitions say of the programs they carry
    /// out of its stock build's full update package on its server: the
    /// init scripts, the service descriptions, the accounts and the build
    /// properties of each partition that carries such programs, written
    /// under `out` as the partition and then the path in it. Only the
    /// parts of the package that hold these files are downloaded, each
    /// checked against the package's own sum of it.
    Described {
        /// The device configuration, devices/<codename>.toml.
        #[arg(long)]
        config: PathBuf,
        /// A partition to take them out of; vendor, odm and system_ext
        /// when none is named.
        #[arg(long = "partition")]
        partitions: Vec<String>,
        /// The folder to write the files under, which is not there yet.
        #[arg(long)]
        out: PathBuf,
    },
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::List { image } => list(&image),
        Cmd::Cat { image, path } => {
            let rd = Ramdisk::decode(&BootImage::read(&image)?.ramdisk)?;
            let e = rd.find(&path).with_context(|| format!("{path} is not in the ramdisk"))?;
            std::io::stdout().write_all(&e.data)?;
            Ok(())
        }
        Cmd::Repack { image, out } => {
            let mut img = BootImage::read(&image)?;
            img.ramdisk = Ramdisk::decode(&img.ramdisk)?.encode()?;
            write(&out, &img, &img.to_bytes()?)
        }
        Cmd::Boot { kernel, ramdisk, out } => {
            let mut img = BootImage::read(&ramdisk)?;
            img.kernel = BootImage::read(&kernel)?.kernel;
            write(&out, &img, &img.to_bytes()?)
        }
        Cmd::Recovery { stock, binary, system_init, config, font, mono, mono_license, isolate_usb, display_test, out } => {
            let stock_bytes = std::fs::read(&stock).with_context(|| format!("read {}", stock.display()))?;
            let size = partition_size(&stock_bytes, &stock)?;
            let read = |p: &PathBuf| std::fs::read(p).with_context(|| format!("read {}", p.display()));
            skyward_config::DeviceConfig::load(&config)?;
            let (binary, system_init, config, font, mono, mono_license) =
                (read(&binary)?, read(&system_init)?, read(&config)?, read(&font)?, read(&mono)?, read(&mono_license)?);
            // The bootloader holds the rollback index of each partition
            // against the one stored on the phone: the stock recovery set
            // the bar the built recovery has to keep up with, as an index
            // below it is refused as a rollback even unlocked.
            let rollback_index = avb::stock_rollback_index(&stock_bytes)
                .with_context(|| format!("{} has no vbmeta image the rollback index is read of", stock.display()))?;
            // Phones whose recovery is a ramdisk fragment of vendor_boot,
            // as MediaTek's Android 16 builds are, carry no recovery
            // partition image: the recovery fragment is rebuilt in place and
            // the whole vendor_boot partition is written out.
            let files = RamdiskFiles {
                binary: &binary,
                system_init: &system_init,
                config: &config,
                font: &font,
                mono: &mono,
                mono_license: &mono_license,
            };
            let bring_up = BringUp { isolate_usb, display_test };
            if stock_bytes.starts_with(b"VNDRBOOT") {
                let mut vb = vendor_boot::VendorBoot::read(&stock_bytes).with_context(|| format!("read {}", stock.display()))?;
                let index = vb
                    .recovery_fragment()
                    .with_context(|| format!("{} has no recovery ramdisk fragment", stock.display()))?;
                // Every fragment can contribute files that survive the
                // kernel's concatenated unpack (init reads /prop.default and
                // /system/build.prop, and both fragments carry them), so the
                // props and init.rc service changes go into all fragments,
                // not only the recovery fragment.
                for i in 0..vb.fragments.len() {
                    let mut rd = Ramdisk::decode(&vb.fragments[i].data)?;
                    if i == index {
                        skyward_ramdisk(&mut rd, &stock, &files, bring_up)?;
                        vb.fragments[i].data = rd.encode()?;
                    } else {
                        let mut changed = false;
                        changed |= patch_adbd_service(&mut rd)?;
                        let props = rewrite_props(&mut rd)?;
                        changed |= props > 0;
                        if bring_up.isolate_usb {
                            changed |= isolate_stock_services(&mut rd)?;
                        }
                        if changed {
                            vb.fragments[i].data = rd.encode()?;
                        }
                        if props > 0 {
                            println!("fragment {i}: rewrote {props} property file(s)");
                        }
                    }
                }
                let (ramdisk, dtb) = (vb.vendor_ramdisk_size(), vb.dtb.len());
                let bytes = vb.to_bytes()?;
                let whole = avb::footed(&bytes, "vendor_boot", size, &Sha256::digest(&bytes), rollback_index)?;
                std::fs::write(&out, &whole).with_context(|| format!("write {}", out.display()))?;
                println!(
                    "wrote {} ({} bytes vendor ramdisk, {} bytes dtb, {} bytes in all)",
                    out.display(),
                    ramdisk,
                    dtb,
                    whole.len()
                );
                return Ok(());
            }
            let mut img = BootImage::read(&stock)?;
            let mut rd = Ramdisk::decode(&img.ramdisk)?;
            skyward_ramdisk(&mut rd, &stock, &files, bring_up)?;
            img.ramdisk = rd.encode()?;
            let bytes = img.to_bytes()?;
            write(&out, &img, &avb::footed(&bytes, "recovery", size, &Sha256::digest(&bytes), rollback_index)?)
        }
        Cmd::Stock { config, out } => {
            let stock = skyward_config::DeviceConfig::load(&config)?.stock.with_context(|| format!("{} names no stock build", config.display()))?;
            println!("version={}\npackage={}\nrecovery={}", stock.version, stock.package, stock.recovery);
            match out {
                Some(out) => take_stock_recovery(&stock, &out),
                None => Ok(()),
            }
        }
        Cmd::Described { config, partitions, out } => {
            let stock = skyward_config::DeviceConfig::load(&config)?.stock.with_context(|| format!("{} names no stock build", config.display()))?;
            let partitions = if partitions.is_empty() { skyward_programs::phone::PARTITIONS.map(str::to_string).to_vec() } else { partitions };
            described::take(&stock.package, &partitions, &out)
        }
    }
}

/// The partition a recovery is made on, as a full update package names it.
const RECOVERY: &str = "recovery";

/// Take the recovery partition out of the stock build's full update package
/// on its server, reading only what that partition takes of it, and write it
/// to `out` once its SHA-256 is the one the configuration names.
fn take_stock_recovery(stock: &skyward_config::Stock, out: &Path) -> Result<()> {
    let parent = out.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent).with_context(|| format!("make {}", parent.display()))?;
    // Taken out beside where it goes, so it is moved there whole.
    let work = tempfile::Builder::new().prefix(".stock").tempdir_in(parent).with_context(|| format!("make a folder in {}", parent.display()))?;
    let payload = unpayload::Payload::open_url(&stock.package).with_context(|| format!("open {}", stock.package))?;
    let options = unpayload::ExtractOptions { output_dir: work.path().to_path_buf(), partitions: vec![RECOVERY.into()], ..Default::default() };
    let report = |event: unpayload::Event<'_>| match event {
        unpayload::Event::Started { partitions } => {
            for (name, bytes) in partitions {
                println!("taking {name} out of the package: {bytes} bytes");
            }
        }
        unpayload::Event::Extracted(image) => println!("took {} out: {} bytes", image.partition, image.size),
        unpayload::Event::Progress { .. } => {}
    };
    let taken = payload.extract(&options, &report).with_context(|| format!("take {RECOVERY} out of {}", stock.package))?;
    let image = taken.iter().find(|i| i.partition == RECOVERY).with_context(|| format!("{} holds no {RECOVERY} partition", stock.package))?;
    let sum = hex::encode(image.sha256.as_deref().context("the package's own sum of the image was not checked")?);
    ensure!(sum == stock.recovery, "the {RECOVERY} partition in {} has the SHA-256 {sum}, where the configuration names {}", stock.package, stock.recovery);
    std::fs::rename(&image.path, out).with_context(|| format!("move {} to {}", image.path.display(), out.display()))?;
    println!("wrote {} ({} bytes), its SHA-256 the one the configuration names", out.display(), image.size);
    Ok(())
}

/// The size of the partition `stock` fills: all of it, as the phone and a
/// full update package hold it, which its AVB footer ends.
fn partition_size(bytes: &[u8], stock: &Path) -> Result<usize> {
    let footer = bytes.len().checked_sub(64).map(|at| &bytes[at..at + 4]);
    ensure!(
        footer == Some(b"AVBf".as_slice()),
        "{} does not end in an AVB footer; give the whole recovery or vendor_boot partition, as the phone or a full update package holds it",
        stock.display()
    );
    Ok(bytes.len())
}

/// The files Skyward packs into the recovery ramdisk.
struct RamdiskFiles<'a> {
    binary: &'a [u8],
    system_init: &'a [u8],
    config: &'a [u8],
    font: &'a [u8],
    mono: &'a [u8],
    mono_license: &'a [u8],
}

/// Bring-up switches for the image being packed.
#[derive(Clone, Copy)]
struct BringUp {
    isolate_usb: bool,
    display_test: bool,
}

/// Turn a stock recovery ramdisk into Skyward's: the recovery service and
/// the commands that stand for it, the files Skyward reads, the init rules
/// of its file transfer, and the properties that let adbd in as root
/// without authorization on an unlocked phone.
fn skyward_ramdisk(rd: &mut Ramdisk, stock: &Path, files: &RamdiskFiles, bring_up: BringUp) -> Result<()> {
    // A stock recovery ramdisk has no third-party tree; refuse to build
    // on top of another custom recovery.
    if let Some(e) = rd.entries.iter().find(|e| e.name == "FFiles" || e.name.starts_with("twres")) {
        anyhow::bail!("{} holds {}, which is not a stock recovery", stock.display(), e.name);
    }
    rd.replace(paths::RECOVERY, files.binary.to_vec())?;
    // Install scripts look for the commands a stock recovery lacks
    // among its programs, and its unzip there too, a link to ziptool
    // until it points here; the recovery binary is each of them.
    let (_, recovery) = paths::RECOVERY.rsplit_once('/').expect("the recovery binary is in a folder");
    for command in paths::COMMANDS {
        rd.link(command, recovery)?;
    }
    rd.add(paths::SYSTEM_INIT, 0o755, files.system_init.to_vec())?;
    rd.add(paths::CONFIG, 0o644, files.config.to_vec())?;
    rd.add(paths::FONT, 0o644, files.font.to_vec())?;
    rd.add(paths::MONO, 0o644, files.mono.to_vec())?;
    rd.add(paths::MONO_LICENSE, 0o644, files.mono_license.to_vec())?;
    // A stock ramdisk may run logd without any scheduling profiles,
    // and logd stops as soon as it cannot find the one it asks for.
    if rd.find(paths::TASK_PROFILES).is_none() {
        rd.add(paths::TASK_PROFILES, 0o644, TASK_PROFILES.to_vec())?;
    }
    if bring_up.isolate_usb {
        // The stock USB rules stay alone: Skyward's mtp.rc is left out,
        // because it also writes the configfs gadget and sys.usb.config.
        isolate_stock_services(rd)?;
    } else {
        rd.add(paths::MTP_RC, 0o644, MTP_RC.to_vec())?;
    }
    // Rewrite every property file in this ramdisk (prop.default and
    // system/build.prop both set ro.* in recovery; init loads build.prop
    // after prop.default, so touching only prop.default never took effect).
    let props = rewrite_props(rd)?;
    ensure!(props > 0, "no property file with ro.secure/ro.debuggable was found in the recovery ramdisk");
    println!("recovery fragment: rewrote {props} property file(s)");
    // Launch adbd as root in the su domain, with the adbd socket kept.
    patch_adbd_service(rd)?;
    if bring_up.display_test {
        patch_recovery_boot_writes(rd)?;
    }
    Ok(())
}

/// Property values Skyward's bring-up images need in every property file
/// that sets any of them: root adb without authorization, a userdebug build
/// type, and adb as the resting USB configuration.
const PROP_OVERRIDES: [(&str, &str); 7] = [
    ("ro.debuggable", "1"),
    ("ro.build.type", "userdebug"),
    ("ro.secure", "0"),
    ("ro.adb.secure", "0"),
    ("persist.sys.usb.config", "adb"),
    ("service.adb.root", "1"),
    ("ro.ota.allow_downgrade", "true"),
];

/// Rewrite all property files in `rd` that set any of [`PROP_OVERRIDES`] or
/// [`BUILD_VERSION`]: each overridden key keeps its first position with its
/// new value, duplicate occurrences are dropped, missing overridden keys are
/// appended, and the build version lines are removed. Returns how many files
/// changed.
fn rewrite_props(rd: &mut Ramdisk) -> Result<usize> {
    let names: Vec<String> = rd
        .entries
        .iter()
        .filter(|e| e.mode & 0o170000 == 0o100000 && e.data.len() <= 512 * 1024 && !e.data.contains(&0))
        .map(|e| e.name.clone())
        .collect();
    let mut changed = 0;
    for name in names {
        let Some(entry) = rd.find(&name) else { continue };
        let Ok(text) = std::str::from_utf8(&entry.data) else { continue };
        let is_prop_line = |line: &str| -> Option<String> {
            let t = line.trim();
            if t.is_empty() || t.starts_with('#') {
                return None;
            }
            let (key, _) = t.split_once('=')?;
            let key = key.trim();
            if PROP_OVERRIDES.iter().any(|(k, _)| *k == key) || BUILD_VERSION.contains(&key) {
                Some(key.to_string())
            } else {
                None
            }
        };
        let has_key = text.lines().any(|l| is_prop_line(l).is_some());
        if !has_key {
            continue;
        }
        let mut out = String::with_capacity(text.len() + 160);
        let mut seen: Vec<&str> = Vec::new();
        for line in text.lines() {
            if let Some(key) = is_prop_line(line) {
                if BUILD_VERSION.contains(&key.as_str()) {
                    continue;
                }
                if let Some((k, v)) = PROP_OVERRIDES.iter().find(|(k, _)| *k == key)
                    && !seen.contains(k)
                {
                    out.push_str(&format!("{k}={v}\n"));
                    seen.push(k);
                }
                continue;
            }
            out.push_str(line);
            out.push('\n');
        }
        for (k, v) in PROP_OVERRIDES {
            if !seen.contains(&k) {
                out.push_str(&format!("{k}={v}\n"));
            }
        }
        if out.as_bytes() != entry.data.as_slice() {
            rd.replace(&name, out.into_bytes())?;
            changed += 1;
        }
    }
    Ok(changed)
}

/// Give the stock `adbd` service root credentials directly, as the user
/// requested: run `/system/bin/adbd --root_seclabel=u:r:su:s0` as root in the
/// `su` domain, keeping its init socket and dropping `disabled` so it also
/// starts with the default class on boot.
fn patch_adbd_service(rd: &mut Ramdisk) -> Result<bool> {
    const INIT_RC: &str = "system/etc/init/hw/init.rc";
    let Some(entry) = rd.find(INIT_RC) else { return Ok(false) };
    let text = std::str::from_utf8(&entry.data).with_context(|| format!("{INIT_RC} is not UTF-8"))?.to_string();
    let mut out = String::with_capacity(text.len() + 128);
    let mut in_adbd = false;
    let mut patched = false;
    for line in text.lines() {
        if line.trim_start().starts_with("service adbd ") {
            in_adbd = true;
            patched = true;
            out.push_str("service adbd /system/bin/adbd --root_seclabel=u:r:su:s0\n");
            out.push_str("    user root\n");
            out.push_str("    group root\n");
            out.push_str("    seclabel u:r:su:s0\n");
            out.push_str("    socket adbd stream 660 system system\n");
            continue;
        }
        if in_adbd {
            // The options of a service block are indented; the first line
            // that is not ends the block.
            if line.starts_with(' ') || line.starts_with('\t') {
                continue;
            }
            in_adbd = false;
        }
        out.push_str(line);
        out.push('\n');
    }
    if patched {
        rd.replace(INIT_RC, out.into_bytes())?;
    }
    Ok(patched)
}

/// Display bring-up: write half brightness to both PJH110 backlight nodes in
/// `init.recovery.<platform>.rc`'s `on boot` block, before init starts the
/// recovery service, so the panel is lit even before Skyward's own backlight
/// control runs.
fn patch_recovery_boot_writes(rd: &mut Ramdisk) -> Result<()> {
    let targets: Vec<String> = rd
        .entries
        .iter()
        .filter(|e| e.mode & 0o170000 == 0o100000 && e.name.starts_with("init.recovery.") && e.name.ends_with(".rc"))
        .map(|e| e.name.clone())
        .collect();
    ensure!(!targets.is_empty(), "no init.recovery.<platform>.rc in the ramdisk");
    const WRITES: [&str; 2] = [
        "    write /sys/class/leds/lcd-backlight/brightness 2048",
        "    write /sys/kernel/oplus_display/oplus_brightness 2048",
    ];
    for name in targets {
        let text = std::str::from_utf8(&rd.find(&name).expect("entry was listed").data)
            .with_context(|| format!("{name} is not UTF-8"))?
            .to_string();
        let mut out = String::with_capacity(text.len() + 160);
        let mut patched = false;
        for line in text.lines() {
            out.push_str(line);
            out.push('\n');
            if !patched && line.trim() == "on boot" {
                out.push_str("    # Skyward display bring-up: vendor backlight nodes\n");
                for write in WRITES {
                    out.push_str(write);
                    out.push('\n');
                }
                patched = true;
            }
        }
        ensure!(patched, "{name} has no `on boot` block");
        rd.replace(&name, out.into_bytes())?;
    }
    Ok(())
}

/// For bring-up, keep the stock recovery's USB stack to adbd alone: OPPO's
/// `phoenix_recovery` helper is disabled and its `start` line commented
/// out, and `critical`/`reboot_on_failure` are taken off the `recovery`
/// and `phoenix_recovery` service blocks so a crashing Skyward cannot take
/// the phone or adbd down with it.
fn isolate_stock_services(rd: &mut Ramdisk) -> Result<bool> {
    const INIT_RC: &str = "system/etc/init/hw/init.rc";
    let Some(entry) = rd.find(INIT_RC) else { return Ok(false) };
    let original = entry.data.clone();
    let text = std::str::from_utf8(&original).context("init.rc is not UTF-8")?.to_string();
    let mut out = String::with_capacity(text.len() + 128);
    let mut service = String::new();
    for line in text.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("service ") {
            service = rest.split_whitespace().next().unwrap_or_default().to_string();
            out.push_str(line);
            out.push('\n');
            if service == "phoenix_recovery" {
                out.push_str("    disabled\n");
            }
            continue;
        }
        if t.starts_with("on ") || t.starts_with("import ") {
            service.clear();
        }
        if (service == "phoenix_recovery" || service == "recovery")
            && (t == "critical" || t == "reboot_on_failure" || t.starts_with("reboot_on_failure "))
        {
            out.push_str(&format!("    # removed for USB-isolated bring-up: {t}\n"));
            continue;
        }
        if t == "start phoenix_recovery" {
            out.push_str("    # disabled for USB-isolated bring-up: start phoenix_recovery\n");
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    if out.as_bytes() != original.as_slice() {
        rd.replace(INIT_RC, out.into_bytes())?;
        return Ok(true);
    }
    Ok(false)
}

/// What a recovery image says about the build it is: the version and patch
/// levels of its own ramdisk's system and vendor partition, which are older
/// than those installed beside it whenever the phone has taken an update.
/// The phone's secure services read these to tell the secure world which
/// build is running, and keys the installed system made are refused when
/// they say the wrong one, so they are left out here for the recovery to
/// fill in from the installed system once it has that mounted.
const BUILD_VERSION: [&str; 3] = ["ro.build.version.release", "ro.build.version.security_patch", "ro.vendor.build.security_patch"];

/// The scheduling profiles a recovery's programs look up by name. A
/// recovery's cgroup setup mounts no controllers, so of all a system's
/// profiles do, only the timer slack applies here.
const TASK_PROFILES: &[u8] = include_bytes!("task_profiles.json");

/// The init rules that give the USB port file transfer, beside adb or
/// alone, which a stock recovery does not offer.
const MTP_RC: &[u8] = include_bytes!("mtp.rc");

/// A property file without the lines that set any of `names`.
#[cfg(test)]
fn without(props: &[u8], names: &[&str]) -> Vec<u8> {
    let mut out = Vec::with_capacity(props.len());
    for line in props.split_inclusive(|b| *b == b'\n') {
        let key = line.split(|b| *b == b'=').next().unwrap_or_default();
        if !names.iter().any(|n| n.as_bytes() == key) {
            out.extend_from_slice(line);
        }
    }
    out
}

/// Write `bytes`, the image `img` makes, to `out`.
fn write(out: &Path, img: &BootImage, bytes: &[u8]) -> Result<()> {
    std::fs::write(out, bytes).with_context(|| format!("write {}", out.display()))?;
    println!(
        "wrote {} ({} bytes kernel, {} bytes ramdisk, {} bytes in all)",
        out.display(),
        img.kernel.len(),
        img.ramdisk.len(),
        bytes.len()
    );
    Ok(())
}

fn list(image: &Path) -> Result<()> {
    let img = BootImage::read(image)?;
    let h = &img.header;
    println!(
        "header v{}  kernel {} bytes  ramdisk {} bytes  {:?}",
        h.header_version(),
        img.kernel.len(),
        img.ramdisk.len(),
        h.osversionpatch
    );
    if img.ramdisk.is_empty() {
        return Ok(());
    }
    let rd = Ramdisk::decode(&img.ramdisk)?;
    for e in &rd.entries {
        println!("{:06o} {:>5}:{:<5} {:>10}  {}", e.mode, e.uid, e.gid, e.data.len(), e.name);
    }
    println!("{} entries", rd.entries.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lines_that_set_a_name_are_the_only_ones_left_out() {
        let props = b"ro.build.id=TQ\nro.build.version.release=13\nro.build.version.release_or_codename=13\nro.product.name=ishtar\n\
ro.vendor.build.security_patch=2026-10-01\nro.vendor.build.security_patch_level=1\n";
        let out = without(props, &BUILD_VERSION);
        let text = String::from_utf8(out).expect("property files are text");
        assert!(!text.contains("ro.build.version.release=13"));
        assert!(!text.contains("ro.vendor.build.security_patch=2026-10-01"), "the vendor partition's patch level is left out too");
        assert!(text.contains("ro.build.version.release_or_codename=13"), "a longer name is left alone");
        assert!(text.contains("ro.vendor.build.security_patch_level=1"), "a longer name is left alone");
        assert!(text.contains("ro.build.id=TQ") && text.contains("ro.product.name=ishtar"));
    }

    #[test]
    fn the_profiles_name_all_the_recovery_asks_for() {
        let profiles: serde_json::Value = serde_json::from_slice(TASK_PROFILES).expect("the profiles are JSON");
        let names = |key: &str| -> Vec<String> {
            profiles[key].as_array().expect("a list").iter().map(|p| p["Name"].as_str().expect("a name").to_string()).collect()
        };
        let (plain, aggregate) = (names("Profiles"), names("AggregateProfiles"));
        // What libprocessgroup asks for when a program sets its scheduling
        // policy, and what the recovery's own init scripts give logd.
        let asked = [
            "SCHED_SP_DEFAULT",
            "SCHED_SP_BACKGROUND",
            "SCHED_SP_FOREGROUND",
            "SCHED_SP_TOP_APP",
            "SCHED_SP_SYSTEM",
            "SCHED_SP_RT_APP",
            "CPUSET_SP_DEFAULT",
            "CPUSET_SP_BACKGROUND",
            "CPUSET_SP_FOREGROUND",
            "CPUSET_SP_TOP_APP",
            "CPUSET_SP_SYSTEM",
            "CPUSET_SP_RESTRICTED",
            "BlkIOBackground",
            "BlkIOForeground",
            "ServiceCapacityLow",
        ];
        for name in asked {
            assert!(plain.iter().chain(&aggregate).any(|n| n == name), "{name} is missing");
        }
        for a in profiles["AggregateProfiles"].as_array().expect("a list") {
            for part in a["Profiles"].as_array().expect("a list") {
                let part = part.as_str().expect("a name");
                assert!(plain.iter().any(|n| n == part), "{} is made of {part}, which is not a profile", a["Name"]);
            }
        }
    }

    #[test]
    fn the_partition_is_as_large_as_a_stock_image_ending_in_its_footer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("recovery.img");
        let mut whole = vec![0u8; 8192];
        whole[8192 - 64..8192 - 60].copy_from_slice(b"AVBf");
        std::fs::write(&path, &whole).unwrap();
        assert_eq!(partition_size(&whole, &path).unwrap(), 8192);
        assert!(partition_size(&whole[..8000], &path).is_err(), "an image cut short of its partition's end");
        assert!(partition_size(b"AVBf", &path).is_err(), "too short to end in a footer");
    }

    #[test]
    fn a_file_without_a_last_newline_keeps_its_last_line() {
        let out = without(b"a=1\nro.build.version.release=13", &BUILD_VERSION);
        assert_eq!(out, b"a=1\n");
        let kept = without(b"a=1\nb=2", &BUILD_VERSION);
        assert_eq!(kept, b"a=1\nb=2");
    }
}
