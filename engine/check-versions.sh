#!/bin/sh
# Verifies, inside the engine image, that every tool reports the version locked in
# /opt/indie/versions.lock. Usage: check-versions.sh [--json] [path/to/versions.lock]
. /opt/indie/env.sh
exec python3 -I /opt/indie/check_versions.py "$@"
