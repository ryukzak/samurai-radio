#!/bin/sh
# Unattended demo of "a new jingle shows at once as a placeholder": the real
# station TUI (170x50) in a detached tmux, silent (mpv --ao=null), in a
# throwaway RADIO_HOME (demo/slots-home.sh), with the slow stand-in writer
# (examples/fake_slot_writer for `plan`, demo/fake-bin/radio-writer for the
# rest, FAKE_WRITER_SLEEP / FAKE_PLAN_SLEEP) and the stand-in voice worker
# (radio-voice watch, FAKE_VOICE_SECONDS). It presses the keys and prints
# the screen's rows that matter right after each key and while the jingle
# goes writing -> voicing -> ready; then a second run whose writer fails.
# Run from player/ after `cargo build --release --examples`.
set -eu
T=placeholder-demo-$$
W=170
here=$PWD
H=$(sh demo/slots-home.sh manual)
cleanup() {
  tmux kill-session -t "$T" 2>/dev/null || true
  [ -n "${VW:-}" ] && kill "$VW" 2>/dev/null || true
  rm -rf "$H"
}
trap cleanup EXIT INT TERM

# The rows worth seeing: the SCHEDULE's (left) and the studio list's (right)
# lines that hold the new jingle, the picked rows, the states.
show() { # show <label> <pattern>
  echo "--- $1"
  tmux capture-pane -p -t "$T" | grep -E "$2" | sed 's/[[:space:]]*$//' | sed 's/^/  /'
}
left() { cut -c1-72; }
right() { cut -c73-; }
row() { # row <label> <pattern> [left|right]
  echo "--- $1"
  tmux capture-pane -p -t "$T" | grep -E "$2" | ${3:-cat} | sed 's/[[:space:]]*$//' | sed 's/^/  /'
}

start() { # start <writer bin> [env...]
  bin=$1; shift
  tmux new-session -d -s "$T" -x $W -y 50 \
    "cd $here && env RADIO_HOME=$H RADIO_WRITER_BIN=$bin RADIO_VOICE_BIN=$here/demo/fake-bin/radio-voice $* ./target/release/radio-player --url $H/music.wav --ao null; sleep 600"
  sleep 3
}

RADIO_HOME=$H FAKE_VOICE_SECONDS=4 demo/fake-bin/radio-voice watch 2>"$H/fake-voice.log" &
VW=$!
start "$here/target/release/examples/fake_slot_writer" FAKE_WRITER_SLEEP=4 FAKE_PLAN_SLEEP=3

echo "=== a in the SCHEDULE (nothing picked in the studio): a user slot, writing at once"
tmux send-keys -t "$T" a; sleep 0.1
row "a + 0.1 s" '▸[0-9]|fill · slot' cat
sleep 9
row "a + 9 s: written and voiced, the same slot, still picked" '▸[0-9]' left

echo "=== g (git news, studio): the row is there on the next frame, picked"
tmux send-keys -t "$T" g; sleep 0.1
row "g + 0.1 s" 'JINGLES|git-news ' right
sleep 2
row "g + 2 s" 'git-news ' right
sleep 4
row "g + 6 s: written, the same row, still picked (in the voice queue)" '▸' right
sleep 6
row "g + 12 s: voiced" '▸' right

echo "=== F on an empty slot (SCHEDULE, the slot above the user one): writing at once, then voicing, then ready"
tmux send-keys -t "$T" Up; sleep 0.2
tmux send-keys -t "$T" F; sleep 0.1
row "F + 0.1 s: SCHEDULE" '▸[0-9]' left
row "F + 0.1 s: studio list" 'fill · slot' right
sleep 1.5
row "F + 1.5 s: the writer's headline arrives" '▸[0-9]' left
sleep 3
row "F + 4.5 s: voicing" '▸[0-9]' left
sleep 6
row "F + 10 s: ready" '▸[0-9]' left

echo "=== the studio's a (add a jingle here: after this track), routine: closing"
tmux send-keys -t "$T" Tab; sleep 0.2
tmux send-keys -t "$T" a; sleep 0.3
for _ in 1 2; do tmux send-keys -t "$T" Down; sleep 0.05; done
tmux send-keys -t "$T" Enter; sleep 0.1
row "Enter + 0.1 s: its user slot in the SCHEDULE, its row in the studio" '▸[0-9]|closing' cat
sleep 9
row "+ 9 s: written, voicing or ready, the same slot" '▸[0-9]|closing' cat

tmux kill-session -t "$T"
sleep 3 # the player lets go of RADIO_HOME's lock
echo
echo "=== a writer that thinks 2 s, then fails (the stand-in with FAKE_WRITER_FAIL=1)"
printf '#!/bin/sh\nsleep 2\nexec %s "$@"\n' "$here/demo/fake-bin/radio-writer" > "$H/failing-writer.sh"
chmod +x "$H/failing-writer.sh"
start "$H/failing-writer.sh" FAKE_WRITER_FAIL=1
tmux send-keys -t "$T" g; sleep 0.1
row "g + 0.1 s" 'git-news ' right
sleep 3
row "g + 3 s: failed, kept, with the retry key" 'git-news ' right
tmux send-keys -t "$T" F; sleep 0.1
row "F + 0.1 s" '▸[0-9]' left
sleep 3
row "F + 3 s: failed, kept; the picked row's second line has the key" '▸[0-9]|F writes it again' left
