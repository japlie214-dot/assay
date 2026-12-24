#!/bin/sh
# Starts the assay beside this file. An installer that unpacks the plugin may drop the permission to
# run it, so the hooks call `sh assay.sh ...`, which needs none and puts it back.
# Only for the hooks and the pane: the gate knows `assay allow` by the name of the program, and this
# file has another one.
case $1 in
hook | loaded) ;;
*) echo "use the program assay beside this file" >&2; exit 1 ;;
esac
self=$(readlink -f -- "$0")
dir=${self%/*}
[ -x "$dir/assay" ] || chmod u+x "$dir/assay"
exec "$dir/assay" "$@"
