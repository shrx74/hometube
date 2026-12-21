#!/usr/bin/env bash
# Installs HomeTube on Linux: the packages it needs, Docker, the app, and a local Invidious server.
#
#   curl -fsSL https://raw.githubusercontent.com/shrx74/hometube/main/install.sh | bash
#
# Run it again to update. Options: --no-server, --uninstall, --help
set -euo pipefail

REPO="shrx74/hometube"
RUST_NEEDED="1.96"
BIN="/usr/local/bin/hometube"
DESKTOP="/usr/local/share/applications/hometube.desktop"
ICON="/usr/local/share/icons/hicolor/scalable/apps/hometube.svg"
STATS="http://127.0.0.1:3000/api/v1/stats"

WORK=""
NOTES=()

say()  { printf '\n\033[1;31m==>\033[0m \033[1m%s\033[0m\n' "$*"; }
note() { NOTES+=("$*"); printf 'Note: %s\n' "$*"; }
die()  { printf '\nError: %s\n' "$*" >&2; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }

usage() {
    cat <<'TEXT'
Installs or updates HomeTube on Linux.

  --no-server   only install the app, without Docker and the Invidious server
  --uninstall   remove the app and stop its server; your library is kept
  --help        show this text
TEXT
}

cleanup() {
    if [ -n "$WORK" ]; then rm -rf -- "$WORK"; fi
}

# True when version $1 is at least version $2.
at_least() { [ "$(printf '%s\n%s\n' "$2" "$1" | sort -V | head -n1)" = "$2" ]; }

find_family() {
    local ids
    # shellcheck disable=SC1091
    ids="$(. /etc/os-release 2>/dev/null && echo "${ID:-} ${ID_LIKE:-}")" || ids=""
    case " $ids " in
        *" arch "*)                   echo arch ;;
        *" debian "* | *" ubuntu "*)  echo debian ;;
        *" fedora "*)                 echo fedora ;;
        *suse*)                       echo suse ;;
        *)                            echo unknown ;;
    esac
}

# Installs packages without asking again. Standard input is the script itself when it is
# piped into bash, so nothing else may read from it.
packages() {
    case "$FAMILY" in
        arch)   sudo pacman -S --needed --noconfirm "$@" </dev/null ;;
        debian) sudo env DEBIAN_FRONTEND=noninteractive apt-get install -y "$@" </dev/null ;;
        fedora) sudo dnf install -y "$@" </dev/null ;;
        suse)   sudo zypper --non-interactive install "$@" </dev/null ;;
    esac
}

install_packages() {
    say "Installing the packages HomeTube needs"
    case "$FAMILY" in
        arch)
            packages base-devel curl mpv libglvnd libxkbcommon libxkbcommon-x11 \
                libxcursor libxi fontconfig wayland \
                || die "pacman failed. Update your system with 'sudo pacman -Syu', then run this again."
            ;;
        debian)
            sudo apt-get update </dev/null
            packages build-essential curl ca-certificates tar libegl1 libgl1 \
                libxkbcommon0 libxkbcommon-x11-0 libx11-6 libx11-xcb1 libxcursor1 libxi6 \
                libfontconfig1 libwayland-client0 libwayland-egl1
            # Ubuntu 22.04 only has the older libmpv1.
            packages libmpv2 || packages libmpv1
            ;;
        fedora)
            packages gcc gcc-c++ make curl tar mpv-libs libglvnd-egl libglvnd-glx \
                libxkbcommon libxkbcommon-x11 libX11 libX11-xcb libXcursor libXi fontconfig \
                libwayland-client libwayland-egl
            ;;
        suse)
            packages gcc gcc-c++ make curl tar libmpv2 libglvnd libxkbcommon0 \
                libxkbcommon-x11-0 libX11-6 libX11-xcb1 libXcursor1 libXi6 fontconfig \
                libwayland-client0 libwayland-egl1
            ;;
    esac
    if ! have ffmpeg; then
        local name=ffmpeg
        if [ "$FAMILY" = fedora ]; then name=ffmpeg-free; fi
        packages "$name" || note "ffmpeg couldn't be installed. Downloads will be limited to simpler formats."
    fi
}

compose_works() { sudo docker compose version >/dev/null 2>&1; }

install_docker() {
    say "Setting up Docker"
    if ! have docker; then
        case "$FAMILY" in
            arch | suse) packages docker docker-compose ;;
            debian)      packages docker.io ;;
            fedora)      packages moby-engine docker-compose ;;
        esac
    fi
    if have systemctl; then
        sudo systemctl enable --now docker </dev/null || note "Docker's service couldn't be started."
    fi
    if ! compose_works; then
        # The name depends on the system's version and on where Docker came from.
        local name
        for name in docker-compose-plugin docker-compose-v2 docker-compose; do
            packages "$name" >/dev/null 2>&1 || continue
            if compose_works; then break; fi
        done
    fi
    if ! compose_works; then
        note "Docker Compose 2 isn't available here. See https://docs.docker.com/compose/install/linux/ and then press Start in HomeTube."
        return 1
    fi

    local me
    me="$(id -un)"
    if ! id -nG "$me" | tr ' ' '\n' | grep -qx docker; then
        sudo groupadd -f docker
        sudo usermod -aG docker "$me"
        note "You were added to the 'docker' group so HomeTube can start and stop its server. Log out and in once for it to count everywhere."
    fi
}

get_source() {
    local here="${BASH_SOURCE[0]:-}"
    if [ -n "$here" ] && [ -f "$here" ]; then
        here="$(cd "$(dirname "$here")" && pwd)"
        if grep -qs '^name = "hometube"' "$here/Cargo.toml"; then
            SOURCE="$here"
            return
        fi
    fi
    say "Downloading HomeTube"
    SOURCE="$WORK/source"
    mkdir -p "$SOURCE"
    curl -fsSL "https://github.com/$REPO/archive/refs/heads/main.tar.gz" \
        | tar -xz -C "$SOURCE" --strip-components=1
}

build() {
    local cargo=cargo version=""
    if have cargo && have rustc; then
        version="$(cd "$SOURCE" && rustc --version 2>/dev/null | cut -d' ' -f2)" || version=""
    fi
    if [ -z "$version" ] || ! at_least "$version" "$RUST_NEEDED"; then
        say "Getting a temporary copy of Rust (removed again afterwards)"
        export RUSTUP_HOME="$WORK/rustup" CARGO_HOME="$WORK/cargo"
        curl --proto '=https' --tlsv1.2 -fsSL https://sh.rustup.rs -o "$WORK/rustup-init.sh"
        sh "$WORK/rustup-init.sh" -y --quiet --no-modify-path --profile minimal \
            --default-toolchain stable </dev/null
        cargo="$CARGO_HOME/bin/cargo"
        export PATH="$CARGO_HOME/bin:$PATH" RUSTUP_TOOLCHAIN=stable
    fi
    say "Building HomeTube (this takes a few minutes)"
    (cd "$SOURCE" && "$cargo" build --release --locked --target-dir "$WORK/target" </dev/null)
}

install_app() {
    say "Installing the app"
    sudo install -Dm755 "$WORK/target/release/hometube" "$BIN"
    sudo install -Dm644 "$SOURCE/assets/hometube.svg" "$ICON"
    cat >"$WORK/hometube.desktop" <<TEXT
[Desktop Entry]
Type=Application
Name=HomeTube
Comment=Watch videos through your own Invidious server
Exec=$BIN %u
Icon=hometube
Terminal=false
Categories=AudioVideo;Video;Player;
StartupWMClass=hometube
TEXT
    sudo install -Dm644 "$WORK/hometube.desktop" "$DESKTOP"
    if have update-desktop-database; then
        sudo update-desktop-database "$(dirname "$DESKTOP")" >/dev/null 2>&1 || true
    fi
}

answers() { curl -fsS --max-time 5 "$STATS" >/dev/null 2>&1; }

start_server() {
    say "Starting the Invidious server"
    local data="${XDG_DATA_HOME:-$HOME/.local/share}/hometube"
    if [ ! -f "$data/invidious/docker-compose.yml" ] && answers; then
        echo "An Invidious server is already running on port 3000. HomeTube will use that one."
        return
    fi
    local dir
    dir="$("$BIN" --server-files)" || { note "The server's setup file couldn't be written."; return; }
    if ! sudo docker compose -f "$dir/docker-compose.yml" up -d --pull always </dev/null; then
        note "The server didn't start. Open HomeTube and press Start to try again."
        return
    fi
    printf 'Waiting for it to answer'
    for _ in $(seq 60); do
        if answers; then echo " - ready."; return; fi
        printf '.'
        sleep 2
    done
    echo
    note "The server is still starting. If HomeTube can't reach it in a few minutes, look at its messages in the app."
}

uninstall() {
    local file="${XDG_DATA_HOME:-$HOME/.local/share}/hometube/invidious/docker-compose.yml"
    if [ -f "$file" ] && have docker; then
        say "Stopping the server"
        sudo docker compose -f "$file" down </dev/null || note "The server couldn't be stopped."
    fi
    say "Removing the app"
    sudo rm -f -- "$BIN" "$DESKTOP" "$ICON"
    echo "HomeTube is removed. Docker, other packages and your library (${file%/invidious/*}) were kept."
}

main() {
    local server=yes remove=no
    while [ $# -gt 0 ]; do
        case "$1" in
            --no-server) server=no ;;
            --uninstall) remove=yes ;;
            --help | -h) usage; exit 0 ;;
            *) usage >&2; die "Unknown option $1" ;;
        esac
        shift
    done

    [ "$(uname -s)" = Linux ] || die "This script is for Linux."
    [ "$(id -u)" -ne 0 ] || die "Run this as your normal user, without sudo. It asks for your password when it needs it."
    have sudo || die "sudo is needed to install packages."

    if [ "$remove" = yes ]; then
        sudo -v || die "sudo didn't accept that."
        uninstall
        exit 0
    fi

    case "$(uname -m)" in
        x86_64 | aarch64) ;;
        *) note "HomeTube hasn't been tried on $(uname -m) computers." ;;
    esac
    FAMILY="$(find_family)"
    [ "$FAMILY" != unknown ] || die "This script knows Arch, Debian, Ubuntu, Fedora, openSUSE and systems based on them. For others, see 'Build it yourself' in the README."

    echo "This installs HomeTube, the packages it needs and (unless you chose --no-server) Docker with an Invidious server."
    sudo -v || die "sudo didn't accept that."

    # Not /tmp, which is often too small for a build.
    mkdir -p "${XDG_CACHE_HOME:-$HOME/.cache}"
    WORK="$(mktemp -d "${XDG_CACHE_HOME:-$HOME/.cache}/hometube-install.XXXXXX")"
    trap cleanup EXIT

    install_packages
    get_source
    build
    install_app
    if [ "$server" = yes ] && install_docker; then
        start_server
    fi

    say "Done. Open HomeTube from your app menu, or run: hometube"
    if [ ${#NOTES[@]} -gt 0 ]; then
        printf '\nWorth knowing:\n'
        printf '  - %s\n' "${NOTES[@]}"
    fi
}

# Kept last, so that a download that breaks off halfway runs nothing.
main "$@"
