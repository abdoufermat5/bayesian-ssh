#!/usr/bin/env bash

# Bayesian SSH - Unified Packaging Script (.deb & .rpm)
# Creates a single 'bayesian-ssh' package containing CLI, native GPUI desktop
# workstation, and the bssh-mux remote session multiplexer.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"

PKG_NAME="bayesian-ssh"
VERSION="$(grep '^version = ' "${ROOT_DIR}/crates/cli/Cargo.toml" | head -n 1 | cut -d'"' -f2)"
# dpkg and rpm forbid '-' in the upstream version and sort '~' before the final
# release, so 3.0.0-alpha.1 is packaged as 3.0.0~alpha.1. File names keep VERSION:
# GitHub rewrites '~' in release asset names, which would break SHA256SUMS.
PKG_VERSION="${VERSION//-/\~}"
ARCH="$(uname -m)"
if [ "$ARCH" = "x86_64" ]; then
    DEB_ARCH="amd64"
    RPM_ARCH="x86_64"
elif [ "$ARCH" = "aarch64" ]; then
    DEB_ARCH="arm64"
    RPM_ARCH="aarch64"
else
    DEB_ARCH="$ARCH"
    RPM_ARCH="$ARCH"
fi

BUILD_DIR="${ROOT_DIR}/target/package-stage"
OUT_DIR="${ROOT_DIR}/target/packages"

echo "=========================================="
echo "🚀 Packaging ${PKG_NAME} v${VERSION} (${DEB_ARCH})"
echo "=========================================="

# 1. Build release binaries
echo "🔨 Step 1/3: Building Rust release binaries (CLI, GPUI desktop, bssh-mux)..."
cd "${ROOT_DIR}"
cargo build --release --locked \
    --package bayesian-ssh \
    --package bayesian-ssh-gpui \
    --package bssh-mux

# 2. Stage filesystem layout
echo "📁 Step 2/3: Staging package filesystem layout..."
rm -rf "${BUILD_DIR}"
mkdir -p "${BUILD_DIR}/usr/bin"
mkdir -p "${BUILD_DIR}/usr/share/applications"
mkdir -p "${BUILD_DIR}/usr/share/icons/hicolor/128x128/apps"
mkdir -p "${BUILD_DIR}/usr/share/doc/${PKG_NAME}"

# Copy CLI binary and bssh alias
cp "${ROOT_DIR}/target/release/bayesian-ssh" "${BUILD_DIR}/usr/bin/bayesian-ssh"
chmod +x "${BUILD_DIR}/usr/bin/bayesian-ssh"
ln -sf bayesian-ssh "${BUILD_DIR}/usr/bin/bssh"

# Copy native GPUI desktop binary
GPUI_BIN="${ROOT_DIR}/target/release/bayesian-ssh-gpui"
cp "${GPUI_BIN}" "${BUILD_DIR}/usr/bin/bayesian-ssh-gpui"
chmod +x "${BUILD_DIR}/usr/bin/bayesian-ssh-gpui"

# Copy multiplexer binary
MUX_BIN="${ROOT_DIR}/target/release/bssh-mux"
cp "${MUX_BIN}" "${BUILD_DIR}/usr/bin/bssh-mux"
chmod +x "${BUILD_DIR}/usr/bin/bssh-mux"

# Copy Icon if relocated under packaging/icons
if [ -f "${ROOT_DIR}/packaging/icons/128x128.png" ]; then
    cp "${ROOT_DIR}/packaging/icons/128x128.png" "${BUILD_DIR}/usr/share/icons/hicolor/128x128/apps/bayesian-ssh-gpui.png"
fi

# Copy License and README
if [ -f "${ROOT_DIR}/LICENSE" ]; then
    cp "${ROOT_DIR}/LICENSE" "${BUILD_DIR}/usr/share/doc/${PKG_NAME}/LICENSE"
fi
if [ -f "${ROOT_DIR}/README.md" ]; then
    cp "${ROOT_DIR}/README.md" "${BUILD_DIR}/usr/share/doc/${PKG_NAME}/README.md"
fi

# Create Desktop launcher file
cat <<EOF > "${BUILD_DIR}/usr/share/applications/bayesian-ssh-gpui.desktop"
[Desktop Entry]
Name=Bayesian SSH
Comment=Fast and lightweight SSH session manager with Bayesian search, Kerberos, and bastion support
Exec=/usr/bin/bayesian-ssh-gpui
Icon=bayesian-ssh-gpui
Terminal=false
Type=Application
Categories=Development;Network;System;
StartupNotify=true
EOF
chmod 644 "${BUILD_DIR}/usr/share/applications/bayesian-ssh-gpui.desktop"

# 3. Create .deb package
echo "📦 Step 3/3: Building Debian package (.deb)..."
mkdir -p "${OUT_DIR}"
DEB_STAGE="${BUILD_DIR}_deb"
rm -rf "${DEB_STAGE}"
cp -r "${BUILD_DIR}" "${DEB_STAGE}"

mkdir -p "${DEB_STAGE}/DEBIAN"
cat <<EOF > "${DEB_STAGE}/DEBIAN/control"
Package: ${PKG_NAME}
Version: ${PKG_VERSION}
Architecture: ${DEB_ARCH}
Maintainer: Abdoufermat5 <abdoufermat5@users.noreply.github.com>
Section: utils
Priority: optional
Depends: libxcb1, libxcb-xkb1, libxkbcommon0, libxkbcommon-x11-0, libvulkan1
Recommends: mesa-vulkan-drivers, openssh-client, libsecret-tools
Conflicts: bayesian-ssh-cli
Replaces: bayesian-ssh-cli
Homepage: https://github.com/abdoufermat5/bayesian-ssh
Description: Fast and lightweight SSH session manager with Kerberos support
 Bayesian SSH (bssh) is a smart, high-performance SSH session manager featuring
 Bayesian-ranked search, bastion jump-host chaining, Kerberos integration,
 CLI, bssh-mux session multiplexer, and a native GPUI desktop workstation.
EOF

# postinst script for icon cache
cat <<'EOF' > "${DEB_STAGE}/DEBIAN/postinst"
#!/bin/sh
set -e
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t /usr/share/icons/hicolor || true
fi
EOF
chmod 755 "${DEB_STAGE}/DEBIAN/postinst"

DEB_FILE="${OUT_DIR}/${PKG_NAME}_${VERSION}_${DEB_ARCH}.deb"
dpkg-deb --build --root-owner-group "${DEB_STAGE}" "${DEB_FILE}"
echo "✅ Debian package created: ${DEB_FILE}"

# 4. Create .rpm package (if rpmbuild or fpm is available)
if command -v rpmbuild >/dev/null 2>&1; then
    echo "📦 Building RPM package (.rpm)..."
    RPM_TOPDIR="${ROOT_DIR}/target/rpmbuild"
    rm -rf "${RPM_TOPDIR}"
    mkdir -p "${RPM_TOPDIR}/"{BUILD,RPMS,SOURCES,SPECS,SRPMS}

    # List exactly what was staged (the icon is optional).
    RPM_FILES="$(cd "${BUILD_DIR}" && find . \( -type f -o -type l \) | sed 's|^\.||' | sort)"

    # Generate RPM spec file
    SPEC_FILE="${RPM_TOPDIR}/SPECS/${PKG_NAME}.spec"
    cat <<EOF > "${SPEC_FILE}"
Name:           ${PKG_NAME}
Version:        ${PKG_VERSION}
Release:        1%{?dist}
Summary:        Fast and lightweight SSH session manager with Kerberos support
License:        MIT
URL:            https://github.com/abdoufermat5/bayesian-ssh
BuildArch:      ${RPM_ARCH}
Requires:       libxcb, libxkbcommon, libxkbcommon-x11, vulkan-loader
Recommends:     mesa-vulkan-drivers, openssh-clients, libsecret
Conflicts:      bayesian-ssh-cli

%description
Bayesian SSH (bssh) is a smart, high-performance SSH session manager featuring
Bayesian-ranked search, bastion jump-host chaining, Kerberos integration,
CLI, bssh-mux session multiplexer, and a native GPUI desktop workstation.

%install
rm -rf %{buildroot}
mkdir -p %{buildroot}
cp -a "${BUILD_DIR}"/. %{buildroot}/

%post
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t /usr/share/icons/hicolor || true
fi

%files
${RPM_FILES}

%changelog
* Sun Jul 26 2026 Abdoufermat5 <abdoufermat5@users.noreply.github.com> - ${PKG_VERSION}-1
- Release ${PKG_VERSION}
EOF

    rpmbuild -bb --define "_topdir ${RPM_TOPDIR}" "${SPEC_FILE}"
    RPM_RESULT="$(find "${RPM_TOPDIR}/RPMS" -name "*.rpm" | head -n 1)"
    if [ -n "${RPM_RESULT}" ]; then
        RPM_FILE="${OUT_DIR}/${PKG_NAME}-${VERSION}-1.${RPM_ARCH}.rpm"
        cp "${RPM_RESULT}" "${RPM_FILE}"
        echo "✅ RPM package created: ${RPM_FILE}"
    fi
elif command -v fpm >/dev/null 2>&1; then
    echo "📦 Building RPM package using FPM..."
    fpm -s dir -t rpm -n "${PKG_NAME}" -v "${PKG_VERSION}" \
        -a "${RPM_ARCH}" \
        -d "libxcb" -d "libxkbcommon" -d "libxkbcommon-x11" -d "vulkan-loader" \
        --rpm-tag "Recommends: mesa-vulkan-drivers, openssh-clients, libsecret" \
        --description "Fast and lightweight SSH session manager with Kerberos support" \
        --url "https://github.com/abdoufermat5/bayesian-ssh" \
        -C "${BUILD_DIR}" \
        -p "${OUT_DIR}/${PKG_NAME}-${VERSION}-1.${RPM_ARCH}.rpm"
    echo "✅ RPM package created: ${OUT_DIR}/${PKG_NAME}-${VERSION}-1.${RPM_ARCH}.rpm"
else
    echo "ℹ️  rpmbuild or fpm not found. Skipping RPM creation (only .deb created)."
    echo "    To build RPMs locally, install 'rpm' (e.g. sudo apt install rpm)."
fi

echo "=========================================="
echo "🎉 Packaging Complete!"
echo "Outputs in: ${OUT_DIR}"
ls -lh "${OUT_DIR}"
echo "=========================================="
