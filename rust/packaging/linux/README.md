# PadRelay Next Linux preview packages

Build Ubuntu 24.04 `.deb`, `.rpm`, and portable `.tar.gz` packages for the native PadRelay Next editor. These packages use the id `padrelay-next`. They keep the stable PadRelay filenames, package names, and config directory.

The input directory is the `dist/rust-next-linux` tree from `rust/build-linux.sh`. It contains `padrelay-next` and `libSDL3.so.0` in the same directory. The editor loads that library from beside the executable.

```sh
bash rust/packaging/linux/package.sh dist/rust-next-linux dist/rust-next-linux-packages
```

```sh
bash rust/packaging/linux/package.sh [input directory] [output directory]
```

Both arguments are required. Use the Rust toolchain and offline Cargo cache used for the binary, including the `rust-docs` component for the standard library notices. The script reads the repository license, notices, logo, and pinned SDL tree. It writes only these files in the output directory, plus a temporary directory under `/tmp` that it removes:

- `PadRelay-Next-linux-x86_64.tar.gz` and `.sha256`
- `PadRelay-Next-linux-x86_64.deb` and `.sha256`
- `PadRelay-Next-linux-x86_64.rpm` and `.sha256`

Version `0.1.0-dev` is recorded in the packages as Debian/RPM version `0.1.0~dev`.

The script does not install the packages, reload udev on the host, open a controller, or modify the input directory.

Check the packager without a compiled editor:

```sh
bash rust/packaging/linux/test.sh
```

That test builds fixtures under `/tmp`, extracts the archives, and does not install them.

Host tools: `bash`, `dpkg-deb`, `rpmbuild`, `rpm`, `rpm2cpio`, `cpio`, `tar`, `sha256sum`, `md5sum`, `desktop-file-validate`, and `python3`. Ubuntu 24.04 can install the missing ones with `rpm`, `cpio`, and `desktop-file-utils`.
