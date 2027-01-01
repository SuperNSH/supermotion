#!/bin/sh
set -eu

fail() {
    printf 'supermotion install: %s\n' "$1" >&2
    exit 1
}

say() {
    printf '%s\n' "$1"
}

no_release() {
    fail "no release has been published yet, so there is no prebuilt supermotion to install. Build it with Rust instead: cargo install --locked --git https://github.com/supermotionfyi/supermotion supermotion"
}

detect_target() {
    os=$(uname -s)
    machine=$(uname -m)
    case "$os-$machine" in
        Darwin-arm64 | Darwin-aarch64) target=aarch64-apple-darwin ;;
        Darwin-x86_64) target=x86_64-apple-darwin ;;
        Linux-x86_64 | Linux-amd64) target=x86_64-unknown-linux-gnu ;;
        Linux-aarch64 | Linux-arm64) target=aarch64-unknown-linux-gnu ;;
        *)
            fail "no prebuilt supermotion for $os $machine (published: macOS arm64/x86_64, Linux x86_64/arm64). Build it with Rust instead: cargo install --locked --git https://github.com/supermotionfyi/supermotion supermotion"
            ;;
    esac
}

check_version() {
    case "$1" in
        [0-9]*) ;;
        *) return 1 ;;
    esac
    case "$1" in
        *[!0-9A-Za-z.-]*) return 1 ;;
    esac
    return 0
}

release_version() {
    if [ "${SUPERMOTION_VERSION:-}" = latest ]; then
        version=latest
        tag=latest
    elif [ -n "${SUPERMOTION_VERSION:-}" ]; then
        version=${SUPERMOTION_VERSION#v}
        check_version "$version" ||
            fail "'$SUPERMOTION_VERSION' is not a release version. Use latest for the newest build of master, or one that starts with a digit and has only letters, digits, '.' and '-', such as 0.1.0"
        tag=v$version
    else
        probe=$(curl -sS -o /dev/null -w '%{http_code} %{redirect_url}' "$base/releases/latest") ||
            fail "could not reach $base/releases/latest. Check your connection, or set SUPERMOTION_VERSION to a release such as 0.1.0"
        code=${probe%% *}
        tag=${probe#* }
        tag=${tag##*/}
        version=${tag#v}
        if [ "$code" != 302 ] || ! check_version "$version"; then
            code=$(curl -sS -o /dev/null -w '%{http_code}' "$base/releases/tag/latest") ||
                fail "could not reach $base/releases/tag/latest. Check your connection"
            [ "$code" = 200 ] || no_release
            say "no versioned release has been published yet, so this installs the newest build of master"
            version=latest
            tag=latest
        fi
    fi
}

download() {
    curl -fsSL -o "$2" "$1" ||
        fail "could not download $1. Check that release $version exists (SUPERMOTION_VERSION) and that you are online"
}

verify() {
    expected=$(awk 'NR == 1 { print $1 }' "$2")
    if [ "${#expected}" -ne 64 ]; then
        fail "$archive.sha256 does not hold a 64-character SHA-256, so nothing was installed. Run the installer again; if it repeats, report it at https://github.com/supermotionfyi/supermotion/issues"
    fi
    case "$expected" in
        *[!0-9a-f]*)
            fail "$archive.sha256 does not hold a lowercase hexadecimal SHA-256, so nothing was installed. Run the installer again; if it repeats, report it at https://github.com/supermotionfyi/supermotion/issues"
            ;;
    esac
    if command -v sha256sum >/dev/null 2>&1; then
        digest=$(sha256sum "$1")
    elif command -v shasum >/dev/null 2>&1; then
        digest=$(shasum -a 256 "$1")
    else
        fail "sha256sum or shasum is needed to check the download"
    fi
    actual=${digest%% *}
    if [ "$actual" != "$expected" ]; then
        fail "the checksum of $archive does not match $archive.sha256, so nothing was installed. Run the installer again; if it repeats, report it at https://github.com/supermotionfyi/supermotion/issues"
    fi
}

path_hint() {
    case ":$PATH:" in
        *":$install_dir:"*) ;;
        *)
            say "$install_dir is not on your PATH. Add this line to your shell profile (~/.zshrc, ~/.bashrc or ~/.profile), then open a new terminal:"
            say "  export PATH=\"$install_dir:\$PATH\""
            ;;
    esac
}

sudo_prefix=""
if [ "$(id -u)" -ne 0 ]; then
    sudo_prefix="sudo "
fi
apt_install="${sudo_prefix}DEBIAN_FRONTEND=noninteractive apt-get install -y"

has_lib() {
    lib=$1
    shift
    if command -v ldconfig >/dev/null 2>&1 && ldconfig -p 2>/dev/null | grep -qF "$lib"; then
        return 0
    fi
    for candidate in "$@"; do
        if [ -e "$candidate" ]; then
            return 0
        fi
    done
    return 1
}

has_vulkan_icd() {
    for icd_dir in /usr/share/vulkan/icd.d /etc/vulkan/icd.d /usr/local/share/vulkan/icd.d; do
        if [ -d "$icd_dir" ]; then
            for manifest in "$icd_dir"/*.json; do
                if [ -f "$manifest" ]; then
                    return 0
                fi
            done
        fi
    done
    return 1
}

has_nvidia_device() {
    for dev in /dev/nvidia[0-9]* /dev/nvidiactl; do
        if [ -e "$dev" ]; then
            return 0
        fi
    done
    return 1
}

library_hints() {
    if [ "$os" != Linux ] || ! command -v ldd >/dev/null 2>&1; then
        return 0
    fi
    missing=$(ldd "$1" 2>&1 | grep 'not found' || true)
    if [ -n "$missing" ]; then
        say "supermotion needs shared libraries that are not installed:"
        printf '%s\n' "$missing" | sed 's/^/  /'
        packages=""
        case "$missing" in *libfontconfig*) packages="${packages} libfontconfig1" ;; esac
        case "$missing" in *libfreetype*) packages="${packages} libfreetype6" ;; esac
        if [ -n "$packages" ] && command -v apt-get >/dev/null 2>&1; then
            say "  Debian or Ubuntu: ${apt_install}${packages}"
        elif [ -n "$packages" ]; then
            say "  install the fontconfig and freetype libraries with your package manager"
        fi
    fi
    if ! has_lib "libvulkan.so.1" \
        /usr/lib/x86_64-linux-gnu/libvulkan.so.1 \
        /usr/lib/aarch64-linux-gnu/libvulkan.so.1 \
        /usr/lib64/libvulkan.so.1 \
        /usr/lib/libvulkan.so.1 \
        /lib/x86_64-linux-gnu/libvulkan.so.1 \
        /lib/aarch64-linux-gnu/libvulkan.so.1 \
        /lib64/libvulkan.so.1 \
        /usr/local/lib/libvulkan.so.1; then
        say "libvulkan.so.1: not found. Install the Vulkan loader for GPU and Vulkan rendering:"
        if command -v apt-get >/dev/null 2>&1; then
            say "  Debian or Ubuntu: ${apt_install} libvulkan1"
        elif command -v dnf >/dev/null 2>&1; then
            say "  ${sudo_prefix}dnf install vulkan-loader"
        elif command -v pacman >/dev/null 2>&1; then
            say "  ${sudo_prefix}pacman -S vulkan-icd-loader"
        fi
    fi
    if ! has_vulkan_icd && [ -z "${VK_ICD_FILENAMES:-}" ] && [ -z "${VK_DRIVER_FILES:-}" ]; then
        say "vulkan icd: no ICD manifest found in /usr/share/vulkan/icd.d (install mesa-vulkan-drivers for software Vulkan, or your GPU driver's Vulkan ICD)"
        if command -v apt-get >/dev/null 2>&1; then
            say "  Debian or Ubuntu: ${apt_install} mesa-vulkan-drivers"
        fi
    fi
    if has_nvidia_device && ! has_lib "libEGL_nvidia.so.0" \
        /usr/lib64-nvidia/libEGL_nvidia.so.0 \
        /usr/local/nvidia/lib64/libEGL_nvidia.so.0 \
        /usr/local/nvidia/lib/libEGL_nvidia.so.0 \
        /usr/lib/x86_64-linux-gnu/nvidia/libEGL_nvidia.so.0 \
        /usr/lib/x86_64-linux-gnu/nvidia/current/libEGL_nvidia.so.0 \
        /usr/lib/x86_64-linux-gnu/libEGL_nvidia.so.0 \
        /usr/lib/aarch64-linux-gnu/libEGL_nvidia.so.0 \
        /usr/local/lib/libEGL_nvidia.so.0 \
        /lib/x86_64-linux-gnu/libEGL_nvidia.so.0 \
        /lib64/libEGL_nvidia.so.0 \
        /usr/lib64/libEGL_nvidia.so.0 \
        /usr/lib/libEGL_nvidia.so.0 \
        /run/opengl-driver/lib/libEGL_nvidia.so.0; then
        # why: headless Linux NVIDIA drivers return NULL for vkCreateInstance via libGLX_nvidia.so.0, whereas libEGL_nvidia.so.0 exposes the GPU.
        say "nvidia egl: /dev/nvidia* is present but libEGL_nvidia.so.0 was not found; headless GPU Vulkan rendering needs the NVIDIA EGL library"
    fi
}

tool_hints() {
    ffmpeg_bin=${FFMPEG:-ffmpeg}
    if command -v "$ffmpeg_bin" >/dev/null 2>&1; then
        say "ffmpeg: found"
        ffmpeg_ver=$("$ffmpeg_bin" -version 2>/dev/null | awk 'NR == 1 { print $3 }' || true)
        ffmpeg_ver=${ffmpeg_ver#n}
        ffmpeg_ver=${ffmpeg_ver#N}
        case "$ffmpeg_ver" in
            [0-9]*.[0-9]*)
                major=${ffmpeg_ver%%.*}
                rest=${ffmpeg_ver#*.}
                minor=${rest%%[^0-9]*}
                if [ -n "$major" ] && [ -n "$minor" ]; then
                    if [ "$major" -lt 9 ] || { [ "$major" -eq 9 ] && [ "$minor" -lt 1 ]; }; then
                        say "warning: ffmpeg $ffmpeg_ver is older than 9.1; supermotion needs ffmpeg 9.1 or newer"
                    fi
                fi
                ;;
        esac
    else
        if [ -n "${FFMPEG:-}" ]; then
            say "ffmpeg: FFMPEG='$FFMPEG' was not found or is not executable. Install ffmpeg 9.1 or newer for inspect, <Video> clips and --encoder ffmpeg:"
        else
            say "ffmpeg: not found. Install it for inspect, <Video> clips and --encoder ffmpeg. It must be 9.1 or newer, and the ones in Ubuntu 24.04 and 26.04 are too old; check with ffmpeg -version:"
        fi
        case "$os" in
            Darwin) say "  brew install ffmpeg" ;;
            *)
                if command -v apt-get >/dev/null 2>&1; then
                    say "  ${apt_install} ffmpeg"
                elif command -v dnf >/dev/null 2>&1; then
                    say "  ${sudo_prefix}dnf install ffmpeg"
                elif command -v pacman >/dev/null 2>&1; then
                    say "  ${sudo_prefix}pacman -S ffmpeg"
                else
                    say "  install ffmpeg with your distribution's package manager"
                fi
                ;;
        esac
    fi
    if [ "$os" = Linux ]; then
        if command -v espeak-ng >/dev/null 2>&1; then
            say "espeak-ng: found"
        else
            say "espeak-ng: not found. Install it for local speech synthesis:"
            if command -v apt-get >/dev/null 2>&1; then
                say "  ${apt_install} espeak-ng"
            elif command -v dnf >/dev/null 2>&1; then
                say "  ${sudo_prefix}dnf install espeak-ng"
            elif command -v pacman >/dev/null 2>&1; then
                say "  ${sudo_prefix}pacman -S espeak-ng"
            else
                say "  install espeak-ng with your distribution's package manager"
            fi
        fi
    fi
    if [ -n "${NSH:-}" ] || command -v nsh >/dev/null 2>&1; then
        say "nsh: found"
    else
        say "nsh: not found. Install it for supermotion preview: curl -fsSL https://nsh.dev/install.sh | sh"
    fi
}

main() {
    base=${SUPERMOTION_BASE_URL:-https://github.com/supermotionfyi/supermotion}
    base=${base%/}
    if [ -n "${SUPERMOTION_INSTALL_DIR:-}" ]; then
        install_dir=$SUPERMOTION_INSTALL_DIR
    elif [ "$(id -u)" -eq 0 ] && [ -d /usr/local/bin ] && [ -w /usr/local/bin ]; then
        install_dir=/usr/local/bin
    else
        install_dir=$HOME/.local/bin
    fi
    detect_target
    command -v tar >/dev/null 2>&1 || fail "tar is needed to extract the release archive"
    release_version
    archive="supermotion-$version-$target.tar.gz"
    url="$base/releases/download/$tag/$archive"
    tmp=$(mktemp -d)
    staged="$install_dir/.supermotion.$$"
    trap 'rm -rf "$tmp"; rm -f "$staged"' EXIT
    trap 'exit 1' HUP INT TERM
    say "downloading supermotion $version for $target"
    download "$url" "$tmp/$archive"
    download "$url.sha256" "$tmp/$archive.sha256"
    verify "$tmp/$archive" "$tmp/$archive.sha256"
    tar -xzf "$tmp/$archive" -C "$tmp" supermotion
    mkdir -p "$install_dir"
    install -m 0755 "$tmp/supermotion" "$staged"
    mv -f "$staged" "$install_dir/supermotion"
    say "installed $install_dir/supermotion"
    path_hint
    library_hints "$install_dir/supermotion"
    tool_hints
}

main "$@"
