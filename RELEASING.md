# Releasing

Pushing a `vX.Y.Z` tag runs [`.github/workflows/deploy.yml`](.github/workflows/deploy.yml). The workflow:

1. Checks that the tag, `Cargo.toml` and `Cargo.lock` all give the same version, and that `Cargo.lock` is current (a `--locked` build would pass). If not, it fails before building anything.
2. Builds every target with `--release --locked`, from the tagged source exactly as committed. Nothing is patched at build time.
3. Creates the GitHub Release `vX.Y.Z` with GitHub's generated notes ("What's Changed" plus "Full Changelog"). It attaches a bare binary and an archive for each target:
   - `markdown-oxide-vX.Y.Z-<target>` and `markdown-oxide-vX.Y.Z-<target>.tar.gz`, for `aarch64-apple-darwin`, `aarch64-unknown-linux-gnu`, `x86_64-apple-darwin` and `x86_64-unknown-linux-gnu`
   - `markdown-oxide-vX.Y.Z-x86_64-pc-windows-gnu.exe` and `markdown-oxide-vX.Y.Z-x86_64-pc-windows-gnu.zip`

   cargo-binstall finds these assets through `[package.metadata.binstall]` in `Cargo.toml`, so don't rename them.

## Steps

1. Bump `version` in `Cargo.toml`.
2. Refresh the lock file, then commit **both** files:

   ```bash
   cargo update -p markdown-oxide
   git commit -am "chore: bump version to X.Y.Z"
   ```

   Open this as a PR. The PR runs the same check and builds as a dry run, so a stale `Cargo.lock` fails there.
3. Once it is merged, tag the merge commit on `main` and push the tag:

   ```bash
   git tag vX.Y.Z && git push origin vX.Y.Z
   ```

## The Cargo.lock / Cargo.toml version issue

The old workflow rewrote `Cargo.toml`'s version from the tag at build time. The binaries reported the new version, but the tagged source still carried the old one in `Cargo.toml` and/or `Cargo.lock`. Packagers who build from the tag tarball then got the wrong version, or `--locked` failures (#302, #235, #79). The version check now catches this, and the build no longer patches anything.

If the check fails on a pushed tag, fix the versions on `main` and move the tag:

```bash
git tag -d vX.Y.Z && git push origin :refs/tags/vX.Y.Z
# commit the fix, then tag again
```

## Dry run

Actions → Deploy → "Run workflow" (or `gh workflow run deploy.yml --ref <branch>`) builds and packages all 10 assets as workflow artifacts without creating a release. The optional `tag` input checks a specific tag name against `Cargo.toml`.
