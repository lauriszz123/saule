#!/bin/sh
# Saule uninstaller: undoes what install.sh did.
#
#   curl -fsSL https://lauriszz123.github.io/saule/uninstall.sh | sh
#   curl -fsSL https://lauriszz123.github.io/saule/uninstall.sh | sh -s -- --yes
#
# Removes Saule's files from SAULE_HOME, the line install.sh added to
# ~/.zshrc, ~/.bashrc and ~/.profile, and the fish snippet. Every rc file
# keeps the rest of its text exactly. Run twice, the second run finds
# nothing to remove and says so.
#
# Only what Saule writes is removed. Anything else in SAULE_HOME stays, and
# so does SAULE_HOME then. A directory that holds no saule binary and no
# installer `env` file is not a Saule home, and nothing in it is touched,
# so a mistyped SAULE_HOME cannot empty another folder.
#
# Installed packages (packages/, native_packages/) are removed only when
# confirmed on the terminal, or with --yes. Without either, they stay, and a
# later run no longer takes the folder for a Saule home.
#
# Options, after `sh -s --` when piped:
#   --yes, -y         remove installed packages without asking.
#   --keep-packages   keep installed packages without asking.
#
# Environment, given to the `sh` after the pipe:
#   SAULE_HOME            the install root, as given to install.sh. Defaults
#                         to ~/.saule.
#   SAULE_UNINSTALL_YES=1 as --yes.
#   SAULE_KEEP_PACKAGES=1 as --keep-packages. Wins over --yes.
#
# POSIX sh throughout, for the same reason as install.sh: `curl | sh` picks
# the shell.

set -eu

say() { printf 'saule: %s\n' "$*"; }
err() { printf 'saule: error: %s\n' "$*" >&2; exit 1; }

yes="${SAULE_UNINSTALL_YES:-}"
keep="${SAULE_KEEP_PACKAGES:-}"
for arg in "$@"; do
    case "$arg" in
        --yes | -y) yes=1 ;;
        --keep-packages) keep=1 ;;
        *) err "unknown option \`$arg\`. Use --yes or --keep-packages." ;;
    esac
done

[ -n "${HOME:-}" ] || err "HOME is not set"
saule_home="${SAULE_HOME:-$HOME/.saule}"
# Spelled as install.sh spelled it, so the rc line matches byte for byte.
rc_line=". \"$saule_home/env\""

# Each removal is counted, so the summary can tell a second run from a first.
removed=0

# Saule's own names in SAULE_HOME, apart from the two below. `bin/` and
# `env` go last: they are what marks the folder as a Saule home, so an
# interrupted run can be run again.
TOOLCHAIN_FILES="channel staged repl_history update-notice.lock"
TOOLCHAIN_DIRS="tmp"
BIN_FILES="saule saule-lsp .saule.new .saule-lsp.new saule.old saule-lsp.old"
# What installed packages are made of: the trees, the libraries, their
# descriptions, and the receipts `saule list` reads.
PACKAGE_DIRS="packages native_packages native_manifests installed"

remove_file() {
    if [ -e "$1" ] || [ -L "$1" ]; then
        rm -f "$1"
        removed=$((removed + 1))
    fi
}

remove_dir() {
    if [ -d "$1" ]; then
        rm -rf "$1"
        removed=$((removed + 1))
    fi
}

# The directory if nothing is left in it. Says nothing when it is not.
remove_if_empty() {
    [ -d "$1" ] || return 0
    rmdir "$1" 2>/dev/null || return 0
}

# Whether `dir` holds anything at all.
has_entries() {
    [ -d "$1" ] || return 1
    for entry in "$1"/* "$1"/.[!.]* "$1"/..?*; do
        [ -e "$entry" ] || [ -L "$entry" ] && return 0
    done
    return 1
}

looks_like_saule_home() {
    [ -f "$1/bin/saule" ] || [ -f "$1/bin/saule-lsp" ] && return 0
    [ -f "$1/env" ] && grep -q 'Added by the Saule installer' "$1/env" 2>/dev/null
}

# ─── Installed packages ─────────────────────────────────────────────────────
# Asked on /dev/tty, as stdin is the script itself under `curl | sh`.
remove_packages() {
    if [ "$keep" = "1" ]; then
        return 1
    fi
    if [ "$yes" = "1" ]; then
        return 0
    fi
    any=""
    for d in packages native_packages; do
        has_entries "$saule_home/$d" && any=1
    done
    # Nothing installed: nothing to keep.
    [ -n "$any" ] || return 0
    # Tried in a subshell first: a failed `exec` redirection ends the shell.
    if ! (: </dev/tty) 2>/dev/null; then
        say "keeping installed packages: there is no terminal to ask on, and --yes was not given"
        say "they stay in $saule_home; deleting that folder removes them"
        return 1
    fi
    exec 3</dev/tty
    printf 'saule: remove the packages installed in %s too? [y/N] ' "$saule_home" > /dev/tty
    answer=""
    read -r answer <&3 || true
    exec 3<&-
    case "$answer" in
        y | Y | yes | Yes | YES) return 0 ;;
        *) return 1 ;;
    esac
}

# ─── SAULE_HOME ─────────────────────────────────────────────────────────────
remove_home() {
    case "$saule_home" in
        "" | / | "$HOME" | "$HOME"/) err "SAULE_HOME is \`$saule_home\`, which is not a Saule home. Nothing was removed." ;;
    esac
    if [ ! -d "$saule_home" ]; then
        return 0
    fi
    if ! looks_like_saule_home "$saule_home"; then
        say "$saule_home has no saule in bin/ and no installer env file, so it is left alone"
        return 0
    fi

    if remove_packages; then
        for d in $PACKAGE_DIRS; do
            remove_dir "$saule_home/$d"
        done
        kept_packages=""
    else
        kept_packages=1
    fi
    for f in $TOOLCHAIN_FILES; do
        remove_file "$saule_home/$f"
    done
    for f in "$saule_home"/update-notice-*.json; do
        remove_file "$f"
    done
    for d in $TOOLCHAIN_DIRS; do
        remove_dir "$saule_home/$d"
    done
    for f in $BIN_FILES; do
        remove_file "$saule_home/bin/$f"
    done
    remove_if_empty "$saule_home/bin"
    remove_file "$saule_home/env"

    if remove_if_empty "$saule_home" && [ ! -d "$saule_home" ]; then
        say "removed $saule_home"
    elif [ -n "$kept_packages" ]; then
        say "removed Saule from $saule_home, keeping the installed packages"
    else
        say "removed Saule from $saule_home; what else is in it was left there"
    fi
}

# ─── Shell profiles ─────────────────────────────────────────────────────────
# install.sh appended "\n$rc_line\n". Each line that is exactly `rc_line`
# goes, with the empty line just before it. The file is rewritten in place,
# so its permissions, owner and any link to it stay.
remove_from_rc() {
    rc="$1"
    [ -f "$rc" ] || return 0
    grep -Fxq "$rc_line" "$rc" || return 0
    tmp="$rc.saule-uninstall.$$"
    awk -v line="$rc_line" '
        held && $0 == line { held = 0; next }
        held { print ""; held = 0 }
        $0 == "" { held = 1; next }
        $0 == line { next }
        { print }
        END { if (held) print "" }
    ' "$rc" > "$tmp" || { rm -f "$tmp"; err "could not rewrite $rc"; }
    cat "$tmp" > "$rc"
    rm -f "$tmp"
    removed=$((removed + 1))
    say "removed the line from ${rc#"$HOME"/}"
}

remove_fish() {
    snippet="$HOME/.config/fish/conf.d/saule.fish"
    [ -f "$snippet" ] || return 0
    # Only install.sh's own snippet: one line, adding this home's bin.
    if [ "$(cat "$snippet")" = "fish_add_path -g $saule_home/bin" ]; then
        rm -f "$snippet"
        removed=$((removed + 1))
        say "removed .config/fish/conf.d/saule.fish"
    fi
}

main() {
    remove_home
    remove_from_rc "$HOME/.zshrc"
    remove_from_rc "$HOME/.bashrc"
    remove_from_rc "$HOME/.profile"
    remove_fish

    if [ "$removed" -eq 0 ]; then
        say "nothing to remove: Saule is not installed in $saule_home"
        return 0
    fi
    printf '\n'
    say "Saule is uninstalled. Open a new shell for PATH to forget it."
    say "Editor plugins are separate; remove them in the editor:"
    printf '  VS Code:   the Extensions view, Saule, Uninstall\n'
    printf '  JetBrains: Settings, Plugins, Installed, Saule, Uninstall\n'
    printf '  Neovim:    remove saule-nvim from the plugin manager'"'"'s list\n'
    printf '\n'
}

main
