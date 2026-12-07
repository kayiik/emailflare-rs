# Releasing

Releases are built by [`.github/workflows/release.yml`](../.github/workflows/release.yml)
when a `v*` tag is pushed.

1. Set `version` in `Cargo.toml` and merge the change to `main`.
2. Tag the merge commit and push the tag:

```bash
git checkout main && git pull --ff-only
git tag -a v0.2.0 -m "v0.2.0"
git push origin v0.2.0
```

The workflow fails if the tag does not match the `Cargo.toml` version.

It publishes:

- `emailflare-x86_64-unknown-linux-musl.tar.gz` (static)
- `emailflare-aarch64-unknown-linux-musl.tar.gz` (static)
- `emailflare-macos-universal.tar.gz`
- `emailflare-x86_64-pc-windows-msvc.zip`
- `SHA256SUMS`
- `ghcr.io/kayiik/emailflare-rs` tagged `X.Y.Z`, `X.Y`, and `latest`, for
  `linux/amd64` and `linux/arm64`

Check the run with `gh run watch` and the assets with
`gh release view vX.Y.Z`.
