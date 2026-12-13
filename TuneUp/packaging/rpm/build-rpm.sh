#!/usr/bin/env bash
# Build an RPM from the release binary staged into a source tarball.
# Usage (from the TuneUp/ directory): bash packaging/rpm/build-rpm.sh
set -euo pipefail

VERSION="${VERSION:-0.1.0}"
ARCH="$(uname -m)"
ROOT="$(pwd)"
STAGE="$(mktemp -d)"
TARBALL="$ROOT/target/sparkpc-${VERSION}.tar.gz"
RPMBUILD_DIR="$HOME/rpmbuild"

mkdir -p "$STAGE/usr/bin" \
         "$STAGE/usr/share/applications" \
         "$STAGE/usr/share/icons/hicolor/512x512/apps" \
         target/rpm \
         "$RPMBUILD_DIR/SPECS" "$RPMBUILD_DIR/SOURCES"

install -Dm755 target/release/sparkpc "$STAGE/usr/bin/sparkpc"
install -Dm644 packaging/linux/sparkpc.desktop "$STAGE/usr/share/applications/sparkpc.desktop"
install -Dm644 ui/icons/app-icon.png "$STAGE/usr/share/icons/hicolor/512x512/apps/sparkpc.png"

mkdir -p target
tar -czf "$TARBALL" -C "$STAGE" .
cp "$TARBALL" "$RPMBUILD_DIR/SOURCES/"

cat > "$RPMBUILD_DIR/SPECS/sparkpc.spec" <<EOF
Name:           sparkpc
Version:        ${VERSION}
Release:        1%{?dist}
Summary:        PC optimization and tune-up tool
License:        Unknown
URL:            https://github.com/
Source0:        sparkpc-${VERSION}.tar.gz
BuildArch:      ${ARCH}
Requires:       libwayland-client, libxkbcommon, libGL, fontconfig

%description
SparkPC - Tuneup scans and maintains your PC: junk and privacy
cleaning, startup management, driver and program updates, disk and
duplicate analysis, network checks, crash history and battery health.

%prep
%setup -q -c

%install
cp -a usr %{buildroot}/

%files
/usr/bin/sparkpc
/usr/share/applications/sparkpc.desktop
/usr/share/icons/hicolor/512x512/apps/sparkpc.png

%changelog
* Sat Dec 12 2026 SparkPC - Tuneup <sparkpc@localhost> - ${VERSION}-1
- Initial RPM release
EOF

rpmbuild -bb "$RPMBUILD_DIR/SPECS/sparkpc.spec"
cp "$RPMBUILD_DIR"/RPMS/"${ARCH}"/sparkpc-"${VERSION}"-1.*.rpm target/rpm/
echo "RPM written to target/rpm/"
