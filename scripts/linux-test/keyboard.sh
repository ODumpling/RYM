# To be sourced after desktop.sh. `plug_in` and `unplug` a keyboard, and `press` and `release` a key of it.
# It comes from the kernel, so every desktop would get its keys. A rule for udev, which is removed at the
# end, makes them ignore it, and lets this user read it. Needs sudo.

# It reads every keyboard by itself, also this one.
! pgrep -u "$UID" -f '(^|/)(rym run|rym-desktop)( |$)' > /dev/null || fail "RYM is running and would dictate too. Quit it first."

rule=/run/udev/rules.d/99-rym-test.rules
sudo mkdir -p /run/udev/rules.d
echo "SUBSYSTEM==\"input\", ATTRS{name}==\"rym-test-keyboard\", ENV{LIBINPUT_IGNORE_DEVICE}=\"1\", OWNER=\"$USER\"" |
  sudo tee "$rule" > /dev/null
cleanup+=("sudo rm -f $rule; sudo udevadm control --reload")
sudo udevadm control --reload

keys() {
  node=$(grep -l rym-test-keyboard /sys/class/input/event*/device/name | grep -o 'event[0-9]*')
  [ -n "$node" ] && [ -r "/dev/input/$node" ]
}
plug_in() {
  rm -f "$work/keys"; mkfifo "$work/keys"
  sudo python3 "$here/keyboard.py" < "$work/keys" 2> "$work/keyboard.log" &
  exec 3> "$work/keys"
  until_ok keys
  # Without this, the keys would go to the desktop in use too.
  udevadm info "/dev/input/$node" | grep -q LIBINPUT_IGNORE_DEVICE=1 || fail "the rule does not work"
}
unplug() { exec 3>&-; until_ok no_keys; }
no_keys() { ! grep -q rym-test-keyboard /sys/class/input/event*/device/name; }
cleanup+=("exec 3>&-")
press() { echo "$1 1" >&3; }
release() { echo "$1 0" >&3; }
CONTROL=97 ESCAPE=1
