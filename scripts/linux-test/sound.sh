# To be sourced after desktop.sh. A sound server of its own, and a bus of its own in
# $DBUS_SESSION_BUS_ADDRESS. The default output is `room`, and the default input is a microphone in it.

setsid dbus-run-session -- bash -c 'echo "$DBUS_SESSION_BUS_ADDRESS" > "$0"; pipewire & sleep 0.3; wireplumber & pipewire-pulse & wait' \
  "$work/bus" > "$work/pipewire.log" 2>&1 &
cleanup+=("kill -- -$!")
until_ok pactl info
export DBUS_SESSION_BUS_ADDRESS=$(cat "$work/bus")
# As on a real output, its volume and mute do not change what its monitor hears.
pactl load-module module-null-sink sink_name=room sink_properties=monitor.channel-volumes=false > /dev/null
# They fail until the session manager runs.
until_ok pactl set-default-sink room
pactl load-module module-remap-source master=room.monitor source_name=microphone > /dev/null
until_ok pactl set-default-source microphone
is_default() { pactl get-default-source | grep -qx microphone; }
until_ok is_default
