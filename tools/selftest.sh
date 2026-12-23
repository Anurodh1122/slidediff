#!/usr/bin/env bash
# Runs the real app with scripted input (the app feeds itself keys and dropped files, so the
# desktop, mouse and keyboard are never touched) and checks the report. Windows appear briefly.
# Usage: tools/selftest.sh   (from app\, after a release build; nothing else needed)
cd "$(dirname "$0")/.." || exit 1
EXE=./target/release/slidediff.exe
FX="$(pwd -W)\\fixtures"
fail=0
check() { # name, expected-regex, args...
  name="$1"; want="$2"; shift 2
  timeout 60 "$EXE" "$@" --report selftest.txt >/dev/null 2>&1
  got="$(grep -hE '^(clock_s|view|state|names|sides|HUNG)' selftest.txt | tr '\n' ' ')"
  if echo "$got" | grep -Eq "$want"; then echo "PASS $name"; else echo "FAIL $name"; echo "     want /$want/"; echo "     got  $got"; fail=1; fi
}
V30="$FX\\v30.mp4"; V60="$FX\\v60.mp4"; A="$FX\\s.jpg"; B="$FX\\s.png"
check "Space pauses"                  'playing:false'                 "$V30" "$V30" --seconds 6 --script "0.5=key:Space"
check "Tab goes to mode 3 then 4"     'mode:4'                        "$A" "$B" --seconds 4 --script "0.5=key:Tab;1=key:Tab"
check "number keys set the mode"      'mode:2'                        "$A" "$B" --seconds 4 --script "0.5=key:3"
check "F goes full screen"            'fullscreen:true'               "$A" "$B" --seconds 4 --script "0.5=key:F"
check "F twice comes back"            'fullscreen:false'              "$A" "$B" --seconds 5 --script "0.5=key:F;2=key:F"
check "N toggles smooth"              'smooth:true'                   "$A" "$B" --seconds 4 --script "0.5=key:N"
check "right arrow seeks 5 s forward" 'clock_s=(1\.[89]|2\.[0-9])'    "$V30" "$V30" --seconds 7 --script "0.5=key:Space;1=key:ArrowRight"
check "30 fps: 3 steps forward = frame 3"     'pts=0\.100'  "$V30" "$V30" --paused --seconds 8 --script "0.5=key:Period;1=key:Period;1.5=key:Period"
check "30 fps: 3 forward, 1 back = frame 2"   'pts=0\.067'  "$V30" "$V30" --paused --seconds 9 --script "0.5=key:Period;1=key:Period;1.5=key:Period;2.5=key:Comma"
check "60 fps: 3 forward, 1 back = frame 2 (was 2 frames back)" 'pts=0\.033' "$V60" "$V60" --paused --seconds 9 --script "0.5=key:Period;1=key:Period;1.5=key:Period;2.5=key:Comma"
check "60 fps: 3 forward, 3 back = frame 0"   'pts=0\.000'  "$V60" "$V60" --paused --seconds 11 --script "0.5=key:Period;1=key:Period;1.5=key:Period;2.5=key:Comma;3.2=key:Comma;3.9=key:Comma"
check "drop two files"                'names=\["s.jpg", "s.png"\]'    --seconds 5 --script "0.5=drop:$A|$B"
check "drop one then another"         'names=\["s.jpg", "s.png"\]'    --seconds 6 --script "0.5=drop:$A;2=drop:$B"
check "drop on a full window replaces the first side" 'names=\["s.webp", "s.png"\]' "$A" "$B" --seconds 6 --script "1=drop:$FX\\s.webp"
check "loop is on by default and the video wraps"   'clock_s=(0\.|1\.).*playing:true loop:true' "$V30" "$V30" --at 1.5 --seconds 4
check "key L turns looping off"       'loop:false'                    "$V30" "$V30" --seconds 4 --script "0.5=key:L"
check "key L twice turns it back on"  'loop:true'                     "$V30" "$V30" --seconds 5 --script "0.5=key:L;1.5=key:L"
check "no loop: stops on the last frame" 'clock_s=2\.0.*playing:false loop:false' "$V30" "$V30" --no-loop --at 1.5 --seconds 4
check "no loop: Space at the end plays again from 0" 'clock_s=(0\.|1\.[0-4]).*playing:true loop:false' "$V30" "$V30" --no-loop --at 1.5 --seconds 5 --script "3=key:Space"
check "AV1 video decodes"  'pts=0\.100' "$FX\\av1.mp4" "$FX\\av1.mp4" --paused --seconds 8 --script "0.5=key:Period;1=key:Period;1.5=key:Period"
check "GIF animates: 3 steps forward = frame 3" 'pts=0\.300' "$FX\\anim.gif" "$FX\\anim.gif" --paused --seconds 8 --script "0.5=key:Period;1=key:Period;1.5=key:Period"
check "GIF loops by default" 'clock_s=(0\.|1\.[0-4]).*playing:true loop:true' "$FX\\anim.gif" "$FX\\anim.gif" --at 1.5 --seconds 4
check "a GIF with long frames plays at full speed" 'clock_s=(3\.[5-9]|[4-6]\.)' "$FX\\hold.gif" "$FX\\hold.gif" --seconds 6
check "Escape leaves full screen" 'fullscreen:false.*scripted:2' "$A" "$B" --seconds 5 --script "0.5=key:F;2=key:Escape"
check "runs and exits (no hang)" 'playing:true'                 "$A" "$B" --seconds 3
echo; [ $fail = 0 ] && echo "ALL PASSED" || echo "SOME FAILED"; rm -f selftest.txt; exit $fail
