#!/bin/bash
# Installs some packages: `packages.sh <package>...`. A server that stops answering is asked again, instead
# of holding the test until its time ends.
set -euo pipefail
tries=0
until sudo timeout 300 apt-get install --yes --no-install-recommends --download-only "$@"; do
    if ((++tries > 3)); then
        exit 1
    fi
    # What it knows of the packages can be old, or missing.
    sudo timeout 180 apt-get update || true
done
sudo apt-get install --yes --no-install-recommends "$@"
