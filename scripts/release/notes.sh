#!/usr/bin/env bash
# Writes the header of the release notes to stdout.
#
#   scripts/release/notes.sh <version> <tag> <owner/repo>
set -euo pipefail
version="${1:?usage: notes.sh <version> <tag> <owner/repo>}"
tag="${2:?usage: notes.sh <version> <tag> <owner/repo>}"
repo="${3:?usage: notes.sh <version> <tag> <owner/repo>}"
cat <<NOTES
**Attractor ${version}**: a nonlinear dynamical-system synthesizer (an instrument), as CLAP and VST3.

> Packages are **unsigned**. Release gates that need real audio hardware, manual
> listening or independent hosts are tracked as open in
> [PROGRESS.md](https://github.com/${repo}/blob/${tag}/PROGRESS.md).

| Platform | File |
|---|---|
| Ubuntu (x86-64) | \`attractor-${version}-linux-x86_64.tar.gz\` |
| Windows (x64) | \`attractor-${version}-windows-x86_64.zip\` |

Each archive holds \`Attractor.clap\`, the \`Attractor.vst3\` bundle, the licence,
the third-party notices and \`INSTALL.txt\`. No administrator rights are needed:

| | CLAP | VST3 |
|---|---|---|
| Ubuntu | \`~/.clap/\` | \`~/.vst3/\` |
| Windows | \`%LOCALAPPDATA%\\Programs\\Common\\CLAP\\\` | \`%LOCALAPPDATA%\\Programs\\Common\\VST3\\\` |

Copy the two items there, rescan plugins in your host and add Attractor as an instrument.
Verify the downloads with \`sha256sum -c SHA256SUMS.txt\`. See the
[user guide](https://github.com/${repo}/blob/${tag}/docs/USER_GUIDE.md).
NOTES
