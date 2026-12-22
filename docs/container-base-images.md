# Container base image policy

Service Dockerfiles pin Rust and Debian runtime images by immutable digest. The
tag is retained in a comment immediately above each `FROM` instruction so it
remains readable.

The supported Rust version for Docker builder stages is `1.93.0`, matching
`rust-version = "1.93.0"` in the workspace [Cargo.toml](../Cargo.toml). When the
workspace Rust version changes, update every Rust builder stage and all CI Rust
toolchain pins in the same change.

## Refreshing pinned digests

1. Resolve the platform manifest digest for the desired tag from the container
   registry (for example, `docker buildx imagetools inspect rust:1.93.0`
   or `docker buildx imagetools inspect debian:bookworm-slim`).
2. Update the digest and readable tag comment in
   `services/coordinator/Dockerfile` and `services/node/Dockerfile`.
3. Run the reproducibility and container-related CI workflows.
4. Commit the coordinated tag/digest and policy updates together.

Dependabot's Docker ecosystem configuration in
`.github/dependabot.yml` schedules grouped checks for the service Dockerfiles.
Digest bumps that require manual tag or toolchain policy decisions should be
reviewed rather than applied automatically.

The runtime containers use UID/GID 1000. Bind-mounted CRS and configuration
directories must be readable by UID/GID 1000 (configuration mounts are read-
only), and writable directories such as CRS must be writable when the service
needs to update them.
