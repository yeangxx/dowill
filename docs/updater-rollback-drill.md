# Updater Manifest Mock And Rollback Drill

OpenD v1 beta does not enable a real remote updater. This drill documents the local manifest shape and rollback behavior expected before a remote service exists.

## Mock Manifest

```json
{
  "version": "0.1.0",
  "notes": "local beta smoke",
  "pub_date": "2026-05-01T00:00:00Z",
  "platforms": {
    "windows-x86_64": {
      "url": "file:///local/opend-setup.exe",
      "signature": "mock-signature",
      "checksum": "sha256-placeholder"
    }
  }
}
```

## Rollback Drill

1. Install or unpack the current beta artifact.
2. Save the previous CLI/Desktop artifact and checksum.
3. Simulate a bad update by replacing the new artifact with a renamed local copy.
4. Restore the previous artifact and verify its checksum from `target/release/checksums-*.txt`.
5. Start CLI with `opend version` and Desktop with `tauri build --no-bundle` smoke when applicable.

Result for M26: remote update is intentionally disabled; rollback is documented and checksum-based.
