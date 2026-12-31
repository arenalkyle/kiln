# Signing the installers

| OS | Signature | What the user still sees |
| --- | --- | --- |
| Windows | SignPath Foundation (free for open source), when `package.yml` runs with `sign` | Chrome and SmartScreen can warn until the downloads have a reputation |
| macOS | Ad-hoc, always | "Cannot verify": **Open Anyway** once. Only a paid Apple Developer ID and notarization remove it |
| Linux | None | Nothing |

## Windows: set up once

1. Publish a first release: SignPath takes only projects [already released](https://signpath.org/terms) in the form to be signed. An unsigned one will do.
2. Turn on multi-factor authentication on GitHub and SignPath, then apply at <https://signpath.org/apply>.
3. In the SignPath project, add the trusted build system "GitHub.com" and two artifact configurations, pasted from `packaging/windows/signpath/`: `binaries` and `installer` (use these slugs).
4. In the GitHub repository, under **Settings > Secrets and variables > Actions**, add:
   - secret `SIGNPATH_API_TOKEN`: the token of a SignPath user who may submit
   - variables `SIGNPATH_ORGANIZATION_ID`, `SIGNPATH_PROJECT_SLUG` and `SIGNPATH_SIGNING_POLICY_SLUG` (the test policy first, then the release policy)

## Windows: each signed release

```bash
gh workflow run package.yml --ref main -f sign=true -f publish=true
```

Leave out `publish` to try the test policy. Approve two requests on SignPath, each within 2 hours: first Kiln's four programs, then the installer packed from them. The run then checks the signatures and, with `publish`, makes a draft release.

- A signed run builds on GitHub-hosted runners only; SignPath refuses other builds.
- Every signed file must name the product `Kiln` and the workspace version (`packaging/windows/version_info.rs`, `kiln.iss`).
- `conpty.dll` and `OpenConsole.exe` keep Microsoft's signature. The uninstaller is not signed: Inno Setup makes it while packing, and it is never downloaded.

If Chrome still warns about a signed file, ask for a review in Google Search Console.

## macOS: local builds

`bash packaging/macos/dev.sh` replaces `cargo run -p kiln-app`. It opens `target/debug/Kiln.app`, whose signature is known by its identifier, not its hash, so that macOS can keep the permissions you gave from one build to the next. Never sign a release that way: any program could claim the same identifier. With a certificate, set `KILN_SIGN_IDENTITY` to its name.
