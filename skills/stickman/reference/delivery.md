# Checks and delivery

## Look before you render

1. One still per beat, plus the first frame, an impact frame and the last frame. Open them at full size.
2. Then a contact sheet of the finished file, two frames per second. It shows a bubble over a face, or a beat that never moves:

```sh
ffmpeg -i out/short.mp4 -vf "fps=2,scale=216:-1,tile=8x7" -frames:v 1 out/sheet.png
```

## Read `check` by code

Line wobble produces a hundred or more `MOTION_W003` pops, which bury the warnings that matter. Hide it first:

```sh
supermotion check short/video.tsx > out/check.txt; grep -vE "W003|fix:" out/check.txt
```

| Code | In a stickman short |
|---|---|
| `W018` | **Fix it.** The picture flashes more than three times in a second, which can harm some viewers. |
| `W012` | Fix it: a bubble is too short to read. |
| `W009` | Fix it if the text is a line or a card. A `ShoutWord` may touch the edge for a frame or two. |
| `W011` | Ignore it while a card is dropping in, and fix it anywhere else. |

## A barrage without strobing

A 13-shot roll in 45 frames measured nine flashes a second. Keep the sound at full speed and calm the picture: one `impactFrame` for the whole roll, muzzle flashes at a third of the size, only every fourth shot flashing, and splatter that stays up instead of blinking. Run `check` again, and add a flashing-lights note to the post if `W018` remains.

## Remote renders

Start a long render detached and poll a file. A dropped SSH connection ended one of ours.

```sh
setsid nohup bash job.sh > /dev/null 2>&1 < /dev/null &
```

Have `job.sh` write a log and touch `done` at the end. Compare a SHA-256 of the file on both sides after the download. A GPU render can use the graphics card's encoder; the render's own summary names the encoder that ran.

## Before you say it is done

- `supermotion inspect`: size, frame rate, length and an audio track.
- `supermotion audio analyze` on the finished file.
- State what you could not judge, such as how the voices sound.
