# Local graphics dependency

The native workspace uses wgpu-hal 30.0.2 from patches/wgpu-hal. Both upstream licenses are included. The original registry archive has SHA-256 a57452fe453658e141aafdb09de1028afa498805fab518238ddf372a518813ff. Commit 5bc70bb contains the upstream source used here with plain LF line endings. The only code changes are in src/dx12/mod.rs and src/dx12/instance.rs.

## Why keep this copy

egui-wgpu 0.37.0 enumerates adapters before it calls the app selector. The stock DirectX backend creates a device to inspect each candidate. Its list persists even after String chooses a card. The app needs only the preferred working GPU during ordinary hardware startup. The local helper requests one enumeration on the calling thread. An unrelated thread or later enumeration sees upstream behavior. A default GPU setup, explicit backend selection, failed hardware attempt and software fallback each set their own preference or clear it.

The hardware route skips DXGI software adapters, examines candidates in the original order and stops at the first preferred device. It keeps a working alternate if the preferred class is absent. The pinned DX12 backend classifies hardware as integrated or discrete and returns surface capabilities for the Win32 surface. Keep those assumptions under review when upgrading. If startup moves to a separate thread, confirm selection with the smoke probes.

## Maintenance

1. For an upgrade, review adapter classification, filtering, surface support, enumeration order and egui-wgpu initialization before porting either hunk. Prefer dropping the patch once upstream provides an equivalent early selector.
2. Check regular and low-power startup, explicit backend selection, failed hardware and forced software fallback. Confirm the original fallback order and rendering on multi-GPU and single-GPU hardware when available.
3. Compare matched memory, frame and restore measurements again. The size of the saving depends on how many devices Windows advertises.
