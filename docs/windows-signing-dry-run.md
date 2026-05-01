# Windows Signing Dry Run

This project leaves artifacts unsigned unless signing material is explicitly configured.

## Dry Run Without Secrets

```powershell
cd F:\workspace\home\doWill
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\sign-artifact.ps1 -ArtifactPath .\target\release\opend.exe
```

Expected output when no signing material is present:

```text
No signing configuration found; leaving unsigned: <artifact>
```

## Authenticode Path

Set `OPEND_SIGNTOOL_THUMBPRINT` and optionally `OPEND_SIGNTOOL_TIMESTAMP_URL`. The script calls `signtool sign /fd SHA256 /td SHA256 /tr <timestamp> /sha1 <thumbprint> <artifact>`.

## Custom Command Path

Set `OPEND_SIGNING_COMMAND` with an `{artifact}` placeholder. The release script substitutes the artifact path and fails the build when the command exits non-zero.
