#!/bin/sh
set -eu

data_dir="${MEDIA_SVC_DATA_DIR:-/data}"
overlay="$data_dir/media-svc"
base_file="$data_dir/media-svc.base"
image_bin="/usr/local/bin/media-svc"

if [ -x "$overlay" ] && [ -f "$base_file" ] && [ -x "$image_bin" ]; then
  image_hash=$(sha256sum "$image_bin" | awk '{print $1}')
  base_hash=$(tr -d ' \n' < "$base_file")
  if [ "$image_hash" = "$base_hash" ] && "$overlay" --commit >/dev/null 2>&1; then
    exec "$overlay" "$@"
  fi
fi

exec "$image_bin" "$@"
