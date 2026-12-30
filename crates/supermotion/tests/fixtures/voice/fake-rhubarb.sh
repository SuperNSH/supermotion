#!/bin/sh
printf '%s %s %s %s\n' "$1" "$2" "$3" "$4" >> calls.log
head -c 4 "$6" >> calls.log
[ $# -gt 6 ] && (shift 6; printf '\n%s\n' "$*" >> calls.log)
cat > "$5" <<'JSON'
{
  "metadata": { "soundFile": "audio.wav", "duration": 1.0 },
  "mouthCues": [
    { "start": 0.00, "end": 0.05, "value": "X" },
    { "start": 0.05, "end": 0.15, "value": "A" },
    { "start": 0.15, "end": 0.25, "value": "B" },
    { "start": 0.25, "end": 0.29, "value": "G" },
    { "start": 0.29, "end": 0.40, "value": "C" },
    { "start": 0.40, "end": 0.55, "value": "D" },
    { "start": 0.55, "end": 0.60, "value": "E" },
    { "start": 0.60, "end": 0.70, "value": "F" },
    { "start": 0.70, "end": 0.80, "value": "H" },
    { "start": 0.80, "end": 1.00, "value": "X" }
  ]
}
JSON
