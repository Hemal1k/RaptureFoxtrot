#!/bin/sh
# After installing or updating a package: the udev rule counts for a keyboard that is already plugged in, too.
udevadm control --reload 2>/dev/null || true
udevadm trigger --action=change --subsystem-match=hidraw 2>/dev/null || true
command -v update-desktop-database >/dev/null && update-desktop-database -q /usr/share/applications || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -t /usr/share/icons/hicolor || true
echo 'Rapture Foxtrot: open it from the application menu. After an update the background service changes to the new'
echo 'version at the next login (or: foxtrot stop, then open the app).'
exit 0
