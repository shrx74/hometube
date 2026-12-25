#!/usr/bin/env bash
# Installs HomeTube on Linux: the packages it needs and the app. With --server also Docker and an
# Invidious server on this computer.
#
#   curl -fsSL https://raw.githubusercontent.com/shrx74/hometube/main/install.sh | bash
#
# Run it again to update. Options: --server, --no-server, --build, --verbose, --uninstall, --help
set -euo pipefail

REPO="shrx74/hometube"
RUST_NEEDED="1.96"
BIN="/usr/local/bin/hometube"
DESKTOP="/usr/local/share/applications/hometube.desktop"
ICON="/usr/local/share/icons/hicolor/scalable/apps/hometube.svg"
STATS="http://127.0.0.1:28473/api/v1/stats"
# There once the app or this script has set up a server.
SERVER_FILE="${XDG_DATA_HOME:-$HOME/.local/share}/hometube/invidious/docker-compose.yml"
LOG="${XDG_CACHE_HOME:-$HOME/.cache}/hometube-install.log"

VERBOSE=no
FORCE_BUILD=no
WORK=""
NOTES_FILE=""
SUDO_PID=""
WATCH_PID=""
DOING=""
DONE=()
FAMILY=""
LOCAL_SOURCE=""
SOURCE=""
PREBUILT_BIN=""
PREBUILT_ICON=""

if [ -t 1 ] && [ -z "${NO_COLOR:-}" ]; then
    C_RED=$'\033[1;31m'
    C_GREEN=$'\033[1;32m'
    C_YELLOW=$'\033[1;33m'
    C_BOLD=$'\033[1m'
    C_RESET=$'\033[0m'
else
    C_RED=""
    C_GREEN=""
    C_YELLOW=""
    C_BOLD=""
    C_RESET=""
fi

if [ -t 2 ] && [ -z "${NO_COLOR:-}" ]; then
    E_RED=$'\033[1;31m'
    E_RESET=$'\033[0m'
else
    E_RED=""
    E_RESET=""
fi

say()  { printf '\n%s==>%s %s%s%s\n' "$C_RED" "$C_RESET" "$C_BOLD" "$*" "$C_RESET"; }
note() {
    if [ -n "$NOTES_FILE" ]; then
        printf '%s\n' "$*" >>"$NOTES_FILE"
    fi
    printf 'Note: %s\n' "$*"
}
die()  { printf '\nError: %s\n' "$*" >&2; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }

usage() {
    cat <<'TEXT'
Installs or updates HomeTube on Linux.

  --server      also set up Docker and an Invidious server on this computer
  --no-server   only update the app, and leave a server you have as it is
  --build       build from source instead of downloading the ready-made app
  --verbose, -v show full command output (also saved to the log file)
  --uninstall   remove the app and stop its server; your library is kept
  --help, -h    show this text
TEXT
}

init_log() {
    mkdir -p "$(dirname "$LOG")"
    touch "$LOG"
    chmod 600 "$LOG"
    printf '=== HomeTube install log (%s) ===\n' "$(date -u '+%Y-%m-%dT%H:%M:%SZ')" >"$LOG"
}

start_sudo_keepalive() {
    (
        exec </dev/null >/dev/null 2>&1
        # Not longer than this script itself, also when that was killed.
        while kill -0 "$$"; do
            sudo -n true || exit 0
            sleep 50
        done
    ) &
    SUDO_PID=$!
}

# Runs beside a step, at a terminal: turns the spinner, and answers Ctrl-C right away.
watch_step() {
    local text="$1" i=0
    local frames=('⠋' '⠙' '⠹' '⠸' '⠼' '⠴' '⠦' '⠧' '⠇' '⠏')
    trap 'text="Stopping as soon as that is safe"; printf "\r\033[K%s...\n" "$text"' INT
    while kill -0 "$$" 2>/dev/null; do
        if [ "$VERBOSE" = no ]; then
            printf '\r\033[K%s %s...' "${frames[i]}" "$text"
        fi
        i=$(( (i + 1) % ${#frames[@]} ))
        sleep 0.1 || true
    done
}

end_watch() {
    if [ -n "$WATCH_PID" ]; then
        kill "$WATCH_PID" 2>/dev/null || true
        wait "$WATCH_PID" 2>/dev/null || true
        WATCH_PID=""
        if [ "$VERBOSE" = no ]; then printf '\r\033[K'; fi
    fi
}

# After Ctrl-C, or when the terminal is closed: starts nothing more and says how far it got.
stopped() {
    trap '' INT TERM HUP
    set +e
    end_watch
    printf '\n%sStopped.%s Nothing more is started.\n' "$C_BOLD" "$C_RESET"
    if [ "${#DONE[@]}" -gt 0 ]; then
        printf '\nAlready done, and left as it is:\n'
        printf '  - %s\n' "${DONE[@]}"
    fi
    if [ -n "$DOING" ]; then
        printf '\nNot finished, but parts of it may be there:\n  - %s\n' "$DOING"
    fi
    print_notes
    printf '\nTo go on, run this again. What was done so far is in %s\n' "$LOG"
    exit 130
}

cleanup() {
    end_watch
    if [ -n "$SUDO_PID" ]; then
        kill "$SUDO_PID" 2>/dev/null || true
        wait "$SUDO_PID" 2>/dev/null || true
        SUDO_PID=""
    fi
    if [ -n "$WORK" ]; then
        rm -rf -- "$WORK"
    fi
}

# Package managers started through sudo often finish normally after Ctrl-C, as if nothing happened.
# So the step has to remember it by itself, or it would go on with the next command.
step() {
    trap 'exit 130' INT TERM HUP
    set -e
    "$@"
}

# Run a single step cleanly: quiet with spinner + log file by default, or full output with --verbose.
# Usage: _run_step <allow_fail: yes|no> <idx> <total> <label> <cmd...>
_run_step() {
    local allow_fail="$1" idx="$2" total="$3" label="$4"
    shift 4
    local start_s="$SECONDS" rc=0

    DOING="$label"

    # The step itself always runs in front: bash makes what runs in the background deaf to Ctrl-C.
    if [ -t 1 ]; then
        watch_step "[$idx/$total] $label" &
        WATCH_PID=$!
    fi
    printf '\n--- [%s/%s] %s ---\n' "$idx" "$total" "$label" >>"$LOG"
    if [ "$VERBOSE" = yes ]; then
        printf '\n==> [%s/%s] %s\n' "$idx" "$total" "$label"
        set +e
        ( step "$@" ) 2>&1 | tee -i -a "$LOG"
        rc=${PIPESTATUS[0]}
        set -e
    else
        if [ ! -t 1 ]; then printf '[%s/%s] %s...\n' "$idx" "$total" "$label"; fi
        set +e
        ( step "$@" ) >>"$LOG" 2>&1
        rc=$?
        set -e
    fi
    if [ "$rc" -eq 130 ]; then stopped; fi
    end_watch
    DOING=""

    local elapsed=$(( SECONDS - start_s ))
    if [ "$rc" -eq 0 ]; then
        printf '%s✓%s [%s/%s] %s (%ss)\n' "$C_GREEN" "$C_RESET" "$idx" "$total" "$label" "$elapsed"
        DONE+=("$label")
        return 0
    fi

    if [ "$allow_fail" = yes ]; then
        printf '%s!%s [%s/%s] %s (%ss)\n' "$C_YELLOW" "$C_RESET" "$idx" "$total" "$label" "$elapsed"
        return "$rc"
    fi

    printf '%s✗%s [%s/%s] %s\n' "$E_RED" "$E_RESET" "$idx" "$total" "$label" >&2
    printf '\nLast 35 lines of %s:\n' "$LOG" >&2
    tail -n 35 "$LOG" >&2 || true
    printf '\nFull log: %s\n' "$LOG" >&2
    exit 1
}

run_step() {
    _run_step no "$@"
}

run_step_optional() {
    _run_step yes "$@"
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

detect_local_source() {
    local here="${BASH_SOURCE[0]:-}"
    if [ -n "$here" ] && [ -f "$here" ]; then
        here="$(cd "$(dirname "$here")" && pwd)"
        if grep -qs '^name = "hometube"' "$here/Cargo.toml"; then
            printf '%s\n' "$here"
        fi
    fi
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

# One package source that no longer works makes apt report a failure, though everything needed may
# still be there. So this never stops the script; it only remembers which source it was.
update_package_lists() {
    sudo env LC_ALL=C apt-get update </dev/null 2>&1 | tee -i "$WORK/apt-update" || true
    sed -n "s/^E: The repository '\([^']*\)'.*/\1/p; s/^[EW]: Failed to fetch \([^ ]*\).*/\1/p" \
        "$WORK/apt-update" | sort -u >"$WORK/apt-broken"
    touch "$WORK/apt-updated"
}

# Ends the step when packages couldn't be installed, and names the package sources that don't work.
no_packages() {
    [ -s "$WORK/apt-broken" ] || exit 1
    die "The packages couldn't be installed. This computer has package sources that don't work, which has nothing to do with HomeTube:
$(sed 's/^/  /' "$WORK/apt-broken")
Check your internet connection. If that works, repair or remove them in /etc/apt/sources.list or the folder /etc/apt/sources.list.d, then run this again."
}

install_runtime_packages() {
    case "$FAMILY" in
        arch)
            packages curl tar mpv libglvnd libxkbcommon libxkbcommon-x11 \
                libxcursor libxi fontconfig wayland \
                || die "pacman failed. Update your system with 'sudo pacman -Syu', restart the computer, then run this again."
            ;;
        debian)
            update_package_lists
            packages curl ca-certificates tar libegl1 libgl1 \
                libxkbcommon0 libxkbcommon-x11-0 libx11-6 libx11-xcb1 libxcursor1 libxi6 \
                libfontconfig1 libwayland-client0 libwayland-egl1 || no_packages
            # Ubuntu 22.04 only has the older libmpv1.
            packages libmpv2 || packages libmpv1 || no_packages
            ;;
        fedora)
            packages curl tar mpv-libs libglvnd-egl libglvnd-glx \
                libxkbcommon libxkbcommon-x11 libX11 libX11-xcb libXcursor libXi fontconfig \
                libwayland-client libwayland-egl
            ;;
        suse)
            packages curl tar libmpv2 libglvnd libxkbcommon0 \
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

install_build_packages() {
    case "$FAMILY" in
        arch)
            packages base-devel \
                || die "pacman failed. Update your system with 'sudo pacman -Syu', restart the computer, then run this again."
            ;;
        debian)
            if [ ! -f "$WORK/apt-updated" ]; then update_package_lists; fi
            packages build-essential || no_packages
            ;;
        fedora)
            packages gcc gcc-c++ make
            ;;
        suse)
            packages gcc gcc-c++ make
            ;;
    esac
}

try_prebuilt() {
    if [ "$FORCE_BUILD" = yes ]; then
        echo "Skipping ready-made build (--build requested)."
        return 1
    fi
    if [ "$(uname -m)" != x86_64 ]; then
        echo "No ready-made build for $(uname -m); building from source."
        return 1
    fi
    if [ -n "$LOCAL_SOURCE" ]; then
        echo "Running from a local source checkout; building from source."
        return 1
    fi
    if ! have sha256sum; then
        echo "sha256sum is not available; falling back to source build."
        return 1
    fi

    local dir="$WORK/prebuilt"
    local base="https://github.com/$REPO/releases/latest/download"
    local archive="hometube-linux-x86_64.tar.gz"
    local sums="${archive}.sha256"

    rm -rf -- "$dir"
    mkdir -p "$dir"

    # However long it takes, as building takes far longer. It only gives up when hardly anything comes.
    if ! curl -fsSL --retry 2 --connect-timeout 30 --speed-limit 10000 --speed-time 60 \
        -o "$dir/$archive" "$base/$archive" </dev/null; then
        echo "Could not download $archive; falling back to source build."
        return 1
    fi
    if ! curl -fsSL --retry 2 --max-time 30 -o "$dir/$sums" "$base/$sums" </dev/null; then
        echo "Could not download $sums; falling back to source build."
        return 1
    fi
    if ! (cd "$dir" && sha256sum -c "$sums") </dev/null; then
        echo "Checksum check failed for $archive; falling back to source build."
        return 1
    fi
    if ! tar -xzf "$dir/$archive" -C "$dir" </dev/null; then
        echo "Could not extract $archive; falling back to source build."
        return 1
    fi
    if [ ! -f "$dir/hometube" ] || [ ! -f "$dir/hometube.svg" ]; then
        echo "Archive is missing expected files; falling back to source build."
        return 1
    fi
    chmod +x "$dir/hometube"
    if ! "$dir/hometube" --help </dev/null >/dev/null 2>&1; then
        echo "Downloaded binary did not run on this system; falling back to source build."
        return 1
    fi

    PREBUILT_BIN="$dir/hometube"
    PREBUILT_ICON="$dir/hometube.svg"
    : >"$WORK/prebuilt.ok"
    return 0
}

# After an update that brought a new kernel, the running one can't load what Docker needs any more.
kernel_was_replaced() { [ -d /usr/lib/modules ] && [ ! -d /usr/lib/modules/"$(uname -r)" ]; }

compose_works() { sudo docker compose version </dev/null >/dev/null 2>&1; }

install_docker() {
    local restart=no
    if ! have docker; then
        case "$FAMILY" in
            arch | suse) packages docker docker-compose ;;
            debian)      packages docker.io ;;
            fedora)      packages moby-engine docker-compose ;;
        esac
    fi
    if have systemctl; then
        if ! sudo systemctl enable --now docker </dev/null; then
            if kernel_was_replaced; then
                restart=yes
                note "Your system was updated, and Docker can't run until it is restarted. Restart the computer, then open HomeTube and press Start."
            else
                note "Docker's service couldn't be started."
            fi
        fi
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
        if [ -s "$WORK/apt-broken" ]; then
            note "This computer has package sources that don't work, which has nothing to do with HomeTube: $(paste -sd ';' "$WORK/apt-broken")"
        fi
        return 1
    fi

    local me
    me="$(id -un)"
    case " $(id -nG "$me") " in
        *" docker "*) ;;
        *)
            sudo groupadd -f docker </dev/null
            # These two belong together: nobody is added without hearing about it. The script itself
            # still notices Ctrl-C, and stops after this step.
            trap '' INT TERM HUP
            if sudo usermod -aG docker "$me" </dev/null; then
                note "You were added to the 'docker' group so HomeTube can start and stop its server. Log out and in once for it to count everywhere."
            else
                note "You couldn't be added to the 'docker' group, so HomeTube may not be able to start and stop its server."
            fi
            ;;
    esac
    # Then there is no use in starting the server.
    [ "$restart" = no ]
}

get_source() {
    rm -rf -- "$SOURCE"
    mkdir -p "$SOURCE"
    curl -fsSL "https://github.com/$REPO/archive/refs/heads/main.tar.gz" </dev/null \
        | tar -xz -C "$SOURCE" --strip-components=1
}

build() {
    local cargo=cargo version=""
    if have cargo && have rustc; then
        version="$(cd "$SOURCE" && rustc --version </dev/null 2>/dev/null | cut -d' ' -f2)" || version=""
    fi
    if [ -z "$version" ] || ! at_least "$version" "$RUST_NEEDED"; then
        echo "Getting a temporary copy of Rust (removed again afterwards)"
        export RUSTUP_HOME="$WORK/rustup" CARGO_HOME="$WORK/cargo"
        curl --proto '=https' --tlsv1.2 -fsSL https://sh.rustup.rs -o "$WORK/rustup-init.sh" </dev/null
        sh "$WORK/rustup-init.sh" -y --quiet --no-modify-path --profile minimal \
            --default-toolchain stable </dev/null
        cargo="$CARGO_HOME/bin/cargo"
        export PATH="$CARGO_HOME/bin:$PATH" RUSTUP_TOOLCHAIN=stable
    fi
    echo "Building HomeTube (this takes a few minutes)"
    (cd "$SOURCE" && "$cargo" build --release --locked --target-dir "$WORK/target" </dev/null)
}

install_app() {
    local bin="$WORK/target/release/hometube"
    local icon="$SOURCE/assets/hometube.svg"
    if [ -n "$PREBUILT_BIN" ]; then
        bin="$PREBUILT_BIN"
        icon="$PREBUILT_ICON"
    fi
    sudo install -Dm755 "$bin" "$BIN" </dev/null
    sudo install -Dm644 "$icon" "$ICON" </dev/null
    cat >"$WORK/hometube.desktop" <<TEXT
[Desktop Entry]
Type=Application
Name=HomeTube
Comment=Watch YouTube without an account
Exec=$BIN %u
Icon=hometube
Terminal=false
Categories=AudioVideo;Video;Player;
StartupWMClass=hometube
MimeType=x-scheme-handler/hometube;
TEXT
    sudo install -Dm644 "$WORK/hometube.desktop" "$DESKTOP" </dev/null
    if have update-desktop-database; then
        sudo update-desktop-database "$(dirname "$DESKTOP")" </dev/null >/dev/null 2>&1 || true
    fi
}

answers() { curl -fsS --max-time 5 "$STATS" </dev/null >/dev/null 2>&1; }

start_server() {
    local dir
    dir="$("$BIN" --server-files </dev/null)" || { note "The server's setup file couldn't be written."; return 0; }
    if ! sudo docker compose -f "$dir/docker-compose.yml" up -d --pull always </dev/null; then
        note "The server didn't start. Open HomeTube and press Start to try again."
        return 0
    fi
    printf 'Waiting for it to answer'
    for _ in $(seq 60); do
        if answers; then echo " - ready."; return 0; fi
        printf '.'
        sleep 2
    done
    echo
    note "The server is still starting. If HomeTube can't reach it in a few minutes, look at its messages in the app."
}

stop_server_if_present() {
    local file="$SERVER_FILE"
    [ -f "$file" ] || return 0
    if have docker; then
        sudo docker compose -f "$file" down </dev/null || note "The server couldn't be stopped."
    elif have podman; then
        # Without sudo, as HomeTube starts it.
        env -u COMPOSE_PROJECT_NAME podman compose -f "$file" down </dev/null || note "The server couldn't be stopped."
    fi
}

remove_app_files() {
    sudo rm -f -- "$BIN" "$DESKTOP" "$ICON" </dev/null
}

print_notes() {
    if [ -n "$NOTES_FILE" ] && [ -s "$NOTES_FILE" ]; then
        printf '\nWorth knowing:\n'
        while IFS= read -r line; do
            printf '  - %s\n' "$line"
        done <"$NOTES_FILE"
    fi
}

uninstall() {
    local file="$SERVER_FILE"
    local total=1 idx=1
    if [ -f "$file" ] && { have docker || have podman; }; then
        total=2
        run_step "$idx" "$total" "Stopping the Invidious server" stop_server_if_present
        idx=$((idx + 1))
    fi
    run_step "$idx" "$total" "Removing HomeTube" remove_app_files
    print_notes
    printf '\nHomeTube is removed. Docker, other packages and your library (%s) were kept.\n' "${file%/invidious/*}"
}

main() {
    local server="" remove=no
    while [ $# -gt 0 ]; do
        case "$1" in
            --server)      server=yes ;;
            --no-server)   server=no ;;
            --build)       FORCE_BUILD=yes ;;
            --verbose | -v) VERBOSE=yes ;;
            --uninstall)   remove=yes ;;
            --help | -h)   usage; exit 0 ;;
            *) usage >&2; die "Unknown option $1" ;;
        esac
        shift
    done

    [ "$(uname -s)" = Linux ] || die "This script is for Linux."
    [ "$(id -u)" -ne 0 ] || die "Run this as your normal user, without sudo. It asks for your password when it needs it."
    have sudo || die "sudo is needed to install packages."

    if [ "$remove" = yes ]; then
        sudo -v </dev/null || die "sudo didn't accept that."
        mkdir -p "${XDG_CACHE_HOME:-$HOME/.cache}"
        init_log
        WORK="$(mktemp -d "${XDG_CACHE_HOME:-$HOME/.cache}/hometube-install.XXXXXX")"
        NOTES_FILE="$WORK/notes"
        : >"$NOTES_FILE"
        trap cleanup EXIT
        trap stopped INT TERM HUP
        start_sudo_keepalive
        uninstall
        exit 0
    fi

    case "$(uname -m)" in
        x86_64 | aarch64) ;;
        *) note "HomeTube hasn't been tried on $(uname -m) computers." ;;
    esac
    FAMILY="$(find_family)"
    [ "$FAMILY" != unknown ] || die "This script knows Arch, Debian, Ubuntu, Fedora, openSUSE and systems based on them. For others, see 'Build it yourself' in the README."

    # Without a word about it, a server that is here is updated too, and none is added.
    if [ -z "$server" ]; then
        server=no
        if [ -f "$SERVER_FILE" ]; then server=yes; fi
    fi
    if [ "$server" = yes ]; then
        echo "This installs HomeTube, the packages it needs, and Docker with an Invidious server."
    else
        echo "This installs HomeTube and the packages it needs."
    fi
    sudo -v </dev/null || die "sudo didn't accept that."

    # Not /tmp, which is often too small for a build.
    mkdir -p "${XDG_CACHE_HOME:-$HOME/.cache}"
    init_log
    WORK="$(mktemp -d "${XDG_CACHE_HOME:-$HOME/.cache}/hometube-install.XXXXXX")"
    NOTES_FILE="$WORK/notes"
    : >"$NOTES_FILE"
    trap cleanup EXIT
    trap stopped INT TERM HUP
    start_sudo_keepalive

    LOCAL_SOURCE="$(detect_local_source || true)"
    if [ -n "$LOCAL_SOURCE" ]; then
        SOURCE="$LOCAL_SOURCE"
    else
        SOURCE="$WORK/source"
    fi

    local server_steps=0
    if [ "$server" = yes ]; then
        server_steps=2
    fi

    local can_try_prebuilt=yes
    if [ "$FORCE_BUILD" = yes ] || [ "$(uname -m)" != x86_64 ] || [ -n "$LOCAL_SOURCE" ]; then
        can_try_prebuilt=no
    fi

    local idx=1 total
    if [ "$can_try_prebuilt" = yes ]; then
        total=$(( 3 + server_steps ))
    elif [ -n "$LOCAL_SOURCE" ]; then
        total=$(( 4 + server_steps ))
    else
        total=$(( 5 + server_steps ))
    fi

    run_step "$idx" "$total" "Installing runtime packages" install_runtime_packages
    idx=$((idx + 1))

    local used_prebuilt=no
    if [ "$can_try_prebuilt" = yes ]; then
        if run_step_optional "$idx" "$total" "Downloading ready-made HomeTube" try_prebuilt; then
            if [ -f "$WORK/prebuilt.ok" ]; then
                PREBUILT_BIN="$WORK/prebuilt/hometube"
                PREBUILT_ICON="$WORK/prebuilt/hometube.svg"
                used_prebuilt=yes
            fi
        fi
        idx=$((idx + 1))
        if [ "$used_prebuilt" = no ]; then
            echo "Ready-made build unavailable — building from source instead."
            total=$(( 6 + server_steps ))
        fi
    fi

    if [ "$used_prebuilt" = no ]; then
        run_step "$idx" "$total" "Installing build tools" install_build_packages
        idx=$((idx + 1))
        if [ -z "$LOCAL_SOURCE" ]; then
            run_step "$idx" "$total" "Downloading HomeTube source" get_source
            idx=$((idx + 1))
        fi
        run_step "$idx" "$total" "Building HomeTube (this takes a few minutes)" build
        idx=$((idx + 1))
    fi

    run_step "$idx" "$total" "Installing HomeTube" install_app
    idx=$((idx + 1))

    if [ "$server" = yes ]; then
        if run_step_optional "$idx" "$total" "Setting up Docker" install_docker; then
            idx=$((idx + 1))
            run_step "$idx" "$total" "Starting Invidious server" start_server
        fi
    fi

    say "Done. Open HomeTube from your app menu, or run: hometube"
    print_notes
    if [ "$VERBOSE" = no ]; then
        printf '\nLog saved to: %s\n' "$LOG"
    fi
}

# Kept last, so that a download that breaks off halfway runs nothing.
main "$@"
