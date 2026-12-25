# Eval briefs

Five fixed requests for judging what an agent makes with this skill. They are run by hand with a model, which costs money.

For each brief, in an empty folder:

1. `supermotion init my-video --template blank`, then give the agent this skill and the Request section only.
2. Set the composition to the brief's format.
3. Go through the pass criteria with `check` and with stills from `supermotion strip my-video/video.tsx --at TIMES -o out/beats.png` (make `out` first).

A brief passes when every criterion holds.

## Results

Not run. No brief has been given to a model yet.
