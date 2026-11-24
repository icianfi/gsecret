#!/bin/sh
# Installs gsecret from a GitHub release.
#
#   curl -fsSL https://raw.githubusercontent.com/icianfi/gsecret/main/install.sh | sh
#   sh install.sh [--version vX.Y.Z] [--dir <path>]
#
# Picks the archive for this machine, checks it against its .sha256 and, when an
# authenticated `gh` is available, against the build attestation the release
# workflow signed. Installs into ~/.local/bin by default, with no sudo.
#
# Everything runs inside main(), called on the last line, so a download cut short
# never runs half a script.
set -eu

REPO="icianfi/gsecret"

say() { printf '%s\n' "$*"; }
fail() {
	printf 'error: %s\n' "$*" >&2
	exit 1
}

usage() {
	say "usage: install.sh [--version vX.Y.Z] [--dir <path>]"
	say "  --version  release to install (default: the latest)"
	say "  --dir      where to put the binary (default: ~/.local/bin)"
}

# The archive name for this machine; release.yml builds exactly these four
platform_slug() {
	os=$(uname -s)
	arch=$(uname -m)
	case "${os}/${arch}" in
	Darwin/arm64) echo macos-arm64 ;;
	Darwin/x86_64) echo macos-intel ;;
	Linux/x86_64 | Linux/amd64) echo linux-amd64 ;;
	Linux/aarch64 | Linux/arm64) echo linux-arm64 ;;
	*) fail "no prebuilt binary for ${os} ${arch}; build from source with cargo install --git https://github.com/${REPO}" ;;
	esac
}

# The tag `releases/latest` redirects to, read from the final URL so no API
# call (and no rate limit) is involved
latest_tag() {
	url=$(curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/${REPO}/releases/latest") ||
		fail "could not reach github.com to find the latest release"
	tag=${url##*/}
	case "${tag}" in
	v[0-9]*) echo "${tag}" ;;
	*) fail "could not find the latest release (got ${url})" ;;
	esac
}

sha256_check() {
	if command -v sha256sum >/dev/null 2>&1; then
		sha256sum -c "$1" >/dev/null
	elif command -v shasum >/dev/null 2>&1; then
		shasum -a 256 -c "$1" >/dev/null
	else
		fail "neither sha256sum nor shasum is installed; cannot verify the download"
	fi
}

main() {
	version=""
	dir="${HOME}/.local/bin"
	while [ $# -gt 0 ]; do
		case "$1" in
		--version)
			[ $# -ge 2 ] || fail "--version needs a value"
			version=$2
			shift 2
			;;
		--dir)
			[ $# -ge 2 ] || fail "--dir needs a value"
			dir=$2
			shift 2
			;;
		-h | --help)
			usage
			exit 0
			;;
		*)
			usage >&2
			exit 2
			;;
		esac
	done

	command -v curl >/dev/null 2>&1 || fail "curl is required"
	command -v tar >/dev/null 2>&1 || fail "tar is required"

	slug=$(platform_slug)
	[ -n "${version}" ] || version=$(latest_tag)
	case "${version}" in
	v*) ;;
	*) version="v${version}" ;;
	esac

	asset="gsecret-${slug}-${version}.tar.gz"
	base="https://github.com/${REPO}/releases/download/${version}"

	tmp=$(mktemp -d)
	trap 'rm -rf "${tmp}"' EXIT INT TERM

	say "Downloading gsecret ${version} for ${slug}"
	curl -fsSL -o "${tmp}/${asset}" "${base}/${asset}" ||
		fail "could not download ${base}/${asset}"
	curl -fsSL -o "${tmp}/${asset}.sha256" "${base}/${asset}.sha256" ||
		fail "could not download ${base}/${asset}.sha256"

	(cd "${tmp}" && sha256_check "${asset}.sha256") ||
		fail "the checksum of ${asset} does not match; nothing was installed"
	say "Checksum verified"

	# The checksum comes from the same place as the archive, so it only proves
	# the download is intact. The attestation proves this repository's release
	# workflow built it; checking it needs a logged-in gh
	if command -v gh >/dev/null 2>&1 && gh auth status >/dev/null 2>&1; then
		gh attestation verify "${tmp}/${asset}" --repo "${REPO}" >/dev/null ||
			fail "the build attestation of ${asset} does not verify; nothing was installed"
		say "Build attestation verified"
	else
		say "Skipping the build attestation check (needs gh, logged in):"
		say "  gh attestation verify ${asset} --repo ${REPO}"
	fi

	tar -xzf "${tmp}/${asset}" -C "${tmp}" gsecret
	mkdir -p "${dir}"
	# Copy then rename, so a running gsecret is never left with half a binary
	cp "${tmp}/gsecret" "${dir}/.gsecret.new"
	chmod 0755 "${dir}/.gsecret.new"
	mv -f "${dir}/.gsecret.new" "${dir}/gsecret"
	say "Installed ${dir}/gsecret"

	case ":${PATH}:" in
	*":${dir}:"*) ;;
	*)
		say ""
		say "${dir} is not on your PATH. Add it, for example:"
		say "  echo 'export PATH=\"${dir}:\$PATH\"' >> ~/.zshrc   # or ~/.bashrc"
		;;
	esac
	if [ "$(uname -s)" = Linux ] && ! command -v wl-copy >/dev/null 2>&1 &&
		! command -v xclip >/dev/null 2>&1 && ! command -v xsel >/dev/null 2>&1; then
		say ""
		say "To copy values to the clipboard, install wl-copy, xclip or xsel."
	fi
}

main "$@"
