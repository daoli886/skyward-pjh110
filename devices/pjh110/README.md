# PJH110 stock files (reference)

Extracted from the PJH110 ColorOS 16 full OTA `V16.0.3.500`
(`PJH110_11.F.11_2110_202603161104`, Android 16, security patch 2026-02-01,
kernel `6.12.23-android16-5-o-g7ec760f`).

`skyward-pack` copies only `devices/pjh110.toml` into the ramdisk. The stock
reference files (`fstab.mt6895`, `recovery.fstab`, `modules.load`,
`modules.load.recovery`, `init.recovery.mt6895.rc`) are **not tracked in this
repository**, to avoid redistributing vendor files from the phone's firmware;
extract them from your own PJH110 stock `vendor_boot.img` if you need to
compare:

| File | Origin in stock images | Notes |
| --- | --- | --- |
| `fstab.mt6895` | `vendor_boot.img` → vendor ramdisk fragment 0 (`platform`) → `first_stage_ramdisk/fstab.mt6895` | MT6896 (Dimensity 8200) uses the MT6895 platform fstab. There is no `fstab.mt6896`. |
| `recovery.fstab` | `vendor_boot.img` → vendor ramdisk fragment 1 (`recovery`) → `system/etc/recovery.fstab` | Lists `by-name/recovery` as a legacy physical partition, but the OTA ships no `recovery.img`; the recovery ramdisk is fragment 1 of `vendor_boot.img`. |
| `modules.load` | vendor ramdisk fragment 0 → `lib/modules/modules.load` | Modules loaded by normal boot. |
| `modules.load.recovery` | vendor ramdisk fragment 0 → `lib/modules/modules.load.recovery` | 222 modules loaded by recovery's first-stage init, including `oplus_bsp_tp_*`, `oplus_ft3683g`, panel drivers, `oplus_bsp_haptic*`. |
| `init.recovery.mt6895.rc` | vendor ramdisk fragment 1 → `init.recovery.mt6895.rc` | Imports `/init.recovery.project.rc` and runs `mtk_plpath_utils`. |

The kernel and DTB stay in the stock `boot.img` / `vendor_boot.img` and are
preserved byte-for-byte by the packer; they are not part of this repository.

## vendor_boot.img layout (PJH110, header v4)

- header 2128 bytes, page 4096, `dtb_size` 330100, `bootconfig_size` 94
- vendor ramdisk at 4096: 48117760 bytes = fragment 0 `platform` (type 1,
  offset 0, 37097557 bytes) + fragment 1 `recovery` (type 2, offset
  37097557, 11020203 bytes), both LZ4 legacy framed cpio archives
- dtb at 48123904 (330100 bytes)
- ramdisk table at 48455680 (2 × 108 bytes)
- bootconfig at 48459776 (94 bytes)
- unsigned AVB hash footer at 67108800 with vbmeta at 48463872
  (rollback index 0, partition name `vendor_boot`)

`skyward-pack recovery` detects the `VNDRBOOT` magic, rebuilds fragment 1 in
place, keeps fragment 0, dtb, bootconfig and header fields, and writes the
whole 64 MiB partition back with an AVB footer named `vendor_boot`.
