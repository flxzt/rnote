#!/usr/bin/env bash
set -euo pipefail

# Build (and optionally install) a Fedora 44+ RPM package for HyprNote.
#
# Usage:
#   ./build-aux/fedora-rpm.sh              # Build RPM and install it via dnf
#   ./build-aux/fedora-rpm.sh --rpm-only   # Only build the .rpm in the current directory
#
# Standalone (without cloning first):
#   curl -fsSL https://raw.githubusercontent.com/gurkebaui/HyprNote/main/build-aux/fedora-rpm.sh | bash
#   curl -fsSL https://raw.githubusercontent.com/gurkebaui/HyprNote/main/build-aux/fedora-rpm.sh | bash -s -- --rpm-only

REPO_URL="${HYPRNOTE_REPO_URL:-https://github.com/gurkebaui/HyprNote.git}"
REPO_BRANCH="${HYPRNOTE_BRANCH:-main}"
RPM_ONLY=false

for arg in "$@"; do
    case "$arg" in
        --rpm-only)
            RPM_ONLY=true
            ;;
        -h|--help)
            sed -n '3,12p' "$0"
            exit 0
            ;;
        *)
            echo "Unknown option: $arg" >&2
            exit 1
            ;;
    esac
done

# Verify Fedora >= 44
if [[ -r /etc/os-release ]]; then
    # shellcheck disable=SC1091
    source /etc/os-release
    if [[ "${ID:-}" != "fedora" ]]; then
        echo "Warning: This script is intended for Fedora 44+ (detected: ${PRETTY_NAME:-unknown})." >&2
    elif [[ -n "${VERSION_ID:-}" ]] && (( VERSION_ID < 44 )); then
        echo "Error: Fedora 44 or newer is required (detected Fedora ${VERSION_ID}, gtk4 >= 4.22 needed)." >&2
        exit 1
    fi
fi

echo "==> Installing Fedora build dependencies..."
sudo dnf install -y \
    gcc gcc-c++ clang clang-devel python3 make cmake meson ninja-build git \
    appstream gettext desktop-file-utils shared-mime-info \
    gtk4-devel libadwaita-devel alsa-lib-devel appstream-devel \
    librsvg2-devel libxml2-devel poppler-glib-devel \
    rpm-build rpmdevtools curl ca-certificates

# Ensure Rust/Cargo (>= 1.89) is available
if ! command -v cargo >/dev/null 2>&1; then
    echo "==> Installing Rust toolchain via rustup..."
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain stable
    # shellcheck disable=SC1091
    source "$HOME/.cargo/env"
fi
rustc --version
cargo --version

OUT_DIR="$(pwd)"
WORK_DIR="$(mktemp -d -t hyprnote-rpm-XXXXXX)"
cleanup() {
    rm -rf "$WORK_DIR"
}
trap cleanup EXIT

# Use current checkout if inside HyprNote, otherwise clone into WORK_DIR
if [[ -f "meson.build" && -f "Cargo.toml" && -d "crates/rnote-ui" ]]; then
    SRC_DIR="$WORK_DIR/src"
    mkdir -p "$SRC_DIR"
    tar --exclude='./target' --exclude='./_mesonbuild' -cf - . | tar -C "$SRC_DIR" -xf -
else
    echo "==> Cloning $REPO_URL ($REPO_BRANCH)..."
    SRC_DIR="$WORK_DIR/src"
    git clone --depth=1 --branch "$REPO_BRANCH" "$REPO_URL" "$SRC_DIR"
fi

VERSION="$(sed -nE "s/^project\([^)]*[,[:space:]]version:[[:space:]]*'([^']+)'.*/\1/p" "$SRC_DIR/meson.build" | head -n1)"
VERSION="${VERSION:-0.15.0}"

BUILD_DIR="$WORK_DIR/mesonbuild"
PKG_ROOT="$WORK_DIR/pkgroot"
RPMBUILD_DIR="$WORK_DIR/rpmbuild"

echo "==> Configuring & building HyprNote ${VERSION} (UI + CLI)..."
meson setup --prefix=/usr -Dprofile=default -Dcli=true -Dci=true "$BUILD_DIR" "$SRC_DIR"
meson compile -C "$BUILD_DIR"
DESTDIR="$PKG_ROOT" meson install -C "$BUILD_DIR"

echo "==> Packaging RPM..."
mkdir -p "$RPMBUILD_DIR"/{BUILD,RPMS,SOURCES,SPECS,SRPMS}
cat <<EOF > "$RPMBUILD_DIR/SPECS/hyprnote.spec"
Name:           hyprnote
Version:        ${VERSION}
Release:        1%{?dist}
Summary:        HyprNote (Rnote fork) - Handwritten notes, Markdown/LaTeX, shape snapping & PDF export

License:        GPL-3.0-or-later
URL:            https://github.com/gurkebaui/HyprNote
Provides:       rnote = %{version}-%{release}
Conflicts:      rnote

Requires:       gtk4 >= 4.22
Requires:       libadwaita >= 1.9
Requires:       glib2 >= 2.88
Requires:       cairo
Requires:       alsa-lib
Requires:       librsvg2
Requires:       poppler-glib
Requires:       libxml2
Requires:       hicolor-icon-theme
Requires:       desktop-file-utils
Requires:       shared-mime-info

%description
HyprNote is a fork of Rnote with Markdown & LaTeX text rendering,
Draw & Hold shape snapping, sticker library, image cropping,
one-click PDF export, and an MCP server/IPC interface.

%install
cp -a ${PKG_ROOT}/* %{buildroot}/

%post
/usr/bin/glib-compile-schemas %{_datadir}/glib-2.0/schemas &>/dev/null || :
/usr/bin/gtk4-update-icon-cache -f -t %{_datadir}/icons/hicolor &>/dev/null || :
/usr/bin/update-desktop-database %{_datadir}/applications &>/dev/null || :
/usr/bin/update-mime-database %{_datadir}/mime &>/dev/null || :

%postun
if [ \$1 -eq 0 ] ; then
    /usr/bin/glib-compile-schemas %{_datadir}/glib-2.0/schemas &>/dev/null || :
    /usr/bin/gtk4-update-icon-cache -f -t %{_datadir}/icons/hicolor &>/dev/null || :
    /usr/bin/update-desktop-database %{_datadir}/applications &>/dev/null || :
    /usr/bin/update-mime-database %{_datadir}/mime &>/dev/null || :
fi

%files
%{_bindir}/rnote
%{_bindir}/rnote-cli
%{_datadir}/applications/com.github.flxzt.rnote.desktop
%{_datadir}/glib-2.0/schemas/com.github.flxzt.rnote.gschema.xml
%{_datadir}/fonts/rnote-fonts/
%{_datadir}/icons/hicolor/*
%{_datadir}/locale/*
%{_datadir}/metainfo/com.github.flxzt.rnote.metainfo.xml
%{_datadir}/mime/packages/com.github.flxzt.rnote.xml
%{_datadir}/thumbnailers/rnote.thumbnailer
%{_datadir}/rnote/

%changelog
* $(LC_ALL=C date '+%a %b %d %Y') Gurke Baui <gurkebaui@users.noreply.github.com> - ${VERSION}-1
- Build HyprNote ${VERSION} RPM for Fedora
EOF

rpmbuild --define "_topdir $RPMBUILD_DIR" -bb "$RPMBUILD_DIR/SPECS/hyprnote.spec"

RPM_FILE="$(find "$RPMBUILD_DIR/RPMS" -name '*.rpm' -type f | head -n1)"
RPM_BASENAME="$(basename "$RPM_FILE")"
cp -f "$RPM_FILE" "$OUT_DIR/$RPM_BASENAME"
echo "==> Created RPM: $OUT_DIR/$RPM_BASENAME"

if [[ "$RPM_ONLY" == false ]]; then
    echo "==> Installing $RPM_BASENAME via dnf..."
    sudo dnf install -y "$OUT_DIR/$RPM_BASENAME"
    echo "==> Done! Launch with 'rnote' (or from your app launcher)."
fi
