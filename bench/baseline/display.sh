#!/usr/bin/env bash
# display.sh start|stop NUM: an Xvfb display with Openbox for the baseline.
set -u
num=${2:-77}; here=$(dirname "$(realpath "$0")")
case $1 in
start)
  if DISPLAY=:$num xdpyinfo >/dev/null 2>&1; then exit 0; fi
  setsid nohup Xvfb :$num -screen 0 1320x860x24 -nolisten tcp </dev/null >/tmp/gb-xvfb$num.log 2>&1 &
  for _ in $(seq 50); do DISPLAY=:$num xdpyinfo >/dev/null 2>&1 && break; sleep 0.1; done
  DISPLAY=:$num setsid nohup openbox --config-file "$here/openbox-rc.xml" </dev/null >/tmp/gb-ob$num.log 2>&1 &
  sleep 1 ;;
stop)
  pkill -xf "Xvfb :$num -screen 0 1320x860x24 -nolisten tcp"
  pkill -xf "openbox --config-file $here/openbox-rc.xml"
  for _ in $(seq 50); do DISPLAY=:$num xdpyinfo >/dev/null 2>&1 || break; sleep 0.1; done ;;
esac
