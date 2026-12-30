#!/usr/bin/env bash
# The upstream Linux bundle includes the well-known types used by Temporal.
set -euo pipefail
version=37.1
sha=46f17ec11a31c78aee697c1e588924b8a3c85d72ffbd10690f6b617a331e4bd8
dir=$(mktemp -d "${RUNNER_TEMP:?}/protoc.XXXXXXXX")
curl -fsSL --retry 3 "https://github.com/protocolbuffers/protobuf/releases/download/v$version/protoc-$version-linux-x86_64.zip" -o "$dir/protoc.zip"
echo "$sha  $dir/protoc.zip" | sha256sum --check
unzip -q "$dir/protoc.zip" -d "$dir"
"$dir/bin/protoc" --version
test -f "$dir/include/google/protobuf/timestamp.proto"
printf 'PROTOC=%s/bin/protoc\nPROTOC_INCLUDE=%s/include\n' "$dir" "$dir" >> "${GITHUB_ENV:?}"
