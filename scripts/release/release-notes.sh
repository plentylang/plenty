#!/usr/bin/env bash
# Usage: release-notes.sh VERSION PRERELEASE
# publish.sh validates and uploads the archives and their checksum files.
set -euo pipefail

version="$1"
prerelease="$2"
managed=false
arm_linux=false
experimental=()
for target in ${PLENTY_RELEASE_TARGETS:-x86_64-unknown-linux-gnu}; do
    case "$target" in
        aarch64-unknown-linux-gnu) arm_linux=true; continue ;;
        aarch64-apple-darwin) experimental+=("macOS (Apple Silicon, unnotarized)") ;;
        x86_64-pc-windows-msvc) experimental+=("Windows (x64, unsigned)") ;;
    esac
    managed=true
done

if [ "$prerelease" = true ]; then
    echo 'plenty-manager does not install prereleases.'
    echo
elif [ "$managed" = true ]; then
    cat <<EOF_NOTES
[Set up plenty-manager](https://plentylang.org/docs/tutorial/00-setting-up.html#install-with-plenty-manager), then install Plenty $version and make it your default.

\`\`\`sh
plenty-manager install $version
plenty-manager default $version
\`\`\`

EOF_NOTES
    if [ "$arm_linux" = true ]; then
        echo "On **ARM64 Linux**, use the \`aarch64-unknown-linux-gnu\` archive."
        echo
    fi
fi

if [ "${PLENTY_MACOS_UNAVAILABLE:-false}" = true ]; then
    echo '**macOS unavailable.** GitHub could not assign a Mac runner for this version.'
    echo
fi

echo "For manual installation, download your platform archive and its \`.sha256\` file from **Assets**. Follow the enclosed \`README.md\`."
if [ "${#experimental[@]}" -gt 0 ]; then
    echo
    echo '**Experimental builds**'
    echo
    printf -- '- %s\n' "${experimental[@]}"
fi
