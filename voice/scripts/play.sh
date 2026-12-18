#!/bin/sh
# Play a WAV. SILENT=1 decodes it through mpv with --ao=null (no sound) for unattended runs.
set -eu
if [ "${SILENT:-0}" = 1 ]; then
  mpv --ao=null --no-video --really-quiet "$1"
else
  afplay "$1"
fi
