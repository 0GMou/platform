#!/bin/bash
# Installs some packages: `packages.sh <package>...`. A server that stops answering, or that is so slow that it
# is as if it did, is left for another one, instead of holding the test until its time ends.
set -euo pipefail
mirrors=/etc/apt/apt-mirrors.txt
tries=0
limit=60
until sudo timeout "$limit" apt-get install --yes --no-install-recommends --download-only "$@"; do
    if ((++tries > 3)); then
        exit 1
    fi
    # The first one of these machines is of their own cloud, and some days it gives fifty times less than the
    # one of everybody. What has already come is not asked for again.
    [[ ! -f $mirrors ]] || sudo sed --in-place 's/\(azure.*priority:\)1$/\19/' "$mirrors"
    limit=300
    # What it knows of the packages can be old, or missing.
    sudo timeout 180 apt-get update || true
done
sudo apt-get install --yes --no-install-recommends "$@"
