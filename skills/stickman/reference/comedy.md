# Comedy timing

Numbers are frames at 30 fps. At 120 BPM one beat is 15 frames, so cuts and hits on multiples of 15 land on the music.

## Beat sheet for 20 to 28 seconds

| Part | Frames | Job |
|---|---|---|
| Hook | 0-30 | The premise is already on screen at frame 0. The first hit lands by frame 15 to 30. |
| Beat 1 | to 165 | Setup, hit, deadpan line, reaction |
| Beat 2 | 150 | The same shape, bigger. Skip anything the viewer now knows. |
| Beat 3 | 150 | Bigger again, and a bystander gets the best line |
| Beat 4 | 165 | The music drops out, a slow build, then everything at once |
| Turn | 210 | Quiet. One character says the thing everyone is thinking. Then a small button. |

## A hit

1. **Anticipation, 6 to 8 frames:** squeeze towards the hit, eyes shut.
2. **Impact, 2 frames:** `impactFrame` replaces the background. Use it for the first hit of a beat only.
3. **Hit-stop, 3 frames:** `hit(since)` holds at 1, so the pose freezes.
4. **Recoil, about 12 frames:** `hit(since)` rings down. Drive lean, tilt, squash and camera shake from it.
5. **Aftermath, 15 to 30 frames:** smoke, soot, a blank stare. Then the line.

The line after the hit is funnier than the line before it, and calmer is funnier than louder.

## Reactions

- Eyes change about 4 frames before the body.
- Give each bystander one attitude and keep it: worried, bored, delighted. The turn is when one of them changes.
- Cut to a bystander for the reaction, 25 to 50 frames, close enough that the face fills a third of the frame.
- Let one character look at the camera, once.

## Lines

- 2 to 5 words, 0.7 to 1.6 seconds spoken. A bubble stays at least `0.3 s` per word, and 1 second at minimum.
- 6 to 10 lines in 28 seconds. Leave 5 frames between a line and a bang.
- The headline card carries the setup so that nobody has to explain it.

## Escalation

Change the count and the rhythm: one hit, two on the beat, three quick, then a roll that speeds up. After the roll, cut to near silence. The quiet is what makes the turn land.

## The ending

Reveal something that was there all along, such as a bystander behind the falling body. Say the punchline, wait 10 to 15 frames, then add one small button: a finger goes up, a gun racks. Hold for 2 seconds or more.
