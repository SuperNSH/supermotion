# Native studio: tokens, icons and controls

New studio screens import from `tsx/native-studio-kit.tsx` and nothing else for their look.
See every control in `crates/supermotion/tests/studio/uikit.tsx`. In `crates/supermotion/tests/studio`:

```sh
nsh test uikit.test.tsx                                      # behaviour, headless
nsh test --target macos --headless uikit-shots.test.tsx      # screenshots in /tmp/supermotion-uikit-*.png
```

## Rules

- **Colour** comes from `UI` (`UI.panel`, `UI.textSecondary`), never a hex. Read it inside JSX, a style or `draw`; read
  into a module constant or a component's `const` it stops following `studioTheme`.
- **Surfaces**, back to front: `sunken` (stage surround, track lanes), `base` (window), `panel`, `raised` (buttons),
  `overlay` (popups). `field` is an input, `highlight` the row under the keys in a menu. Separate areas with a
  surface step or one 1 px `UI.line`, not both and not a card.
- **Text**: `text` for values and titles, `textSecondary` for labels, `textTertiary` for units, hints and placeholders.
  `textTertiary` is not for hovered, pressed or highlighted surfaces.
- **Accent** marks selection, focus and a changed value. One `tone="primary"` button per window area. Gold
  (`UI.keyframe`) is only for keyframes, red only for deletion and failure.
- **Tracks**: `TRACKS[TRACK_TONE_OF.video]` gives `fill`, `fillHover`, `line`, `text`. A clip is `fill` with a 3 px `line`
  edge and `text` on it; do not fill it with `line`.
- **Space**: `SPACE` xxs 2, xs 4, sm 6, md 8, lg 12, xl 16, xxl 24. 4 between rows, 6 to 8 inside a control group, 12
  between groups. Panels pad 12 on the left and 6 on the right, where the reset and keyframe columns sit.
- **Size**: `CONTROL_HEIGHT` sm 22, md 26, lg 32. Toolbars and rows use md; sm goes inside headers and tight grids.
  `ROW_HEIGHT` 26, `PANEL_HEADER_HEIGHT` 34, `LABEL_WIDTH` 84. `RADIUS` control 5, panel and popup 8.
- **Type**: `TYPE` micro 10, small 11 (labels, values), body 12 (buttons, menus), strong 12, title 13, large 16. Spread
  `FIGURES` on numbers that change. Sentence case.
- **Icons before words** in toolbars, and always `IconButton`, whose `label` is the tooltip and the accessible name. No
  glyph characters as icons. Choices from a short set are `Segmented` (up to 5), otherwise `Select`; never wrapped chips.
- **Disabled** is the `disabled` prop (opacity 0.4). Text contrast is tested; add a pair to `uikit.test.tsx` when you put
  text on a new surface.

## Values, gestures and undo

`Live<T>` is a value or an accessor. Pass the accessor (`value={opacity}`, `value={() => layer().x}`) so that only that
control reads the signal. `null` means the selection has mixed values: number, select and colour fields then say so.

Every control that drags takes `onBegin`, `onChange`, `onEnd`. A drag sends one `onBegin`, many `onChange`, one `onEnd`:
make it one undo step. An `onChange` outside that pair (typing a number, a key, a preset, reset) is its own step.
`TextField` begins at the first typed character and ends on Return or blur.

A `NumberField` commits when it loses the focus. Do not rebuild the element under the pointer in that `onChange`: nsh then
drops the press that took the focus.

## Controls

`label` is required everywhere and is what a screen reader says. `testID` and `disabled` are optional on every input.
Parts of a composite add a suffix to its `testID`: `x-input`, `opacity-number`, `gradient-stop-0`, `curve-knob-1`,
`angle-dial`, `blend-search`.

| Control | Props besides `label` | Notes |
| --- | --- | --- |
| `Icon` | `name`, `size` 16, `color` | 16 grid, one stroke; use 12, 14, 16 or 20 |
| `Button` | `onPress`, `tone` neutral, primary, danger, ghost, `size`, `icon`, `selected`, `busy`, `shortcut` | |
| `IconButton` | `icon`, `onPress`, `selected`, `shortcut`, `tone` plain, danger, `size` | with `selected` it is a toggle |
| `Segmented` | `options` { value, label, icon? }, `value`, `onChange`, `size`, `grow` | radio group; arrows move |
| `Switch` | `value`, `onChange` | |
| `ResetDot`, `KeyframeToggle` | `changed`, `onReset`; `state` none, animated, key, `onToggle`, `onPrevious`, `onNext` | rows place them for you |
| `NumberField` | `value`, `onChange`, `min`, `max`, `step`, `unit`, `factor`, `decimals`, `prefix`, `width`, `grow`, `onEach`, `format`, `parse`, `scope` | drag, arrows, or type |
| `Slider`, `SliderField` | as `NumberField`, with `min` and `max` required, `origin`, `scale` | `SliderField` adds the number |
| `TextField` | `value`, `onChange`, `onSubmit`, `placeholder`, `lines`, `invalid` | |
| `SearchField` | `value`, `onChange`, `placeholder` | Escape clears, then leaves |
| `Select` | `options` { value, label, group?, icon?, labelStyle? }, `value`, `onChange`, `preview`, `searchable`, `width` | searches long lists by itself |
| `ColorField`, `ColorPanel` | `value`, `onChange`, `swatches`, `alpha`, `compact` | `ColorPanel` is the popup's content. The popup is a `Dialog`: a `Popover`'s text fields get no keys on macOS |
| `GradientEditor` | `value` { angle, stops }, `onChange`, `swatches` | press the bar to add, pull a stop off to delete |
| `AngleField` | `value`, `onChange` | Shift snaps to 15° |
| `CurveEditor` | `value` [x1, y1, x2, y2], `onChange`, `presets` | |
| `Panel`, `PanelHeader` | `style`; `title` or children, `actions` | |
| `Section` | `id`, `title`, `defaultOpen`, `expanded`, `actions` | its state is stored by `id` across launches; `expanded` holds it open meanwhile |
| `PropertyGrid` | `labelWidth`, `keyframes` | `keyframes` keeps the column aligned |
| `PropertyRow` | `caption`, `changed`, `onReset`, `keyframe`, `tooltip` | any controls as children; `caption` is the text shown when `label` repeats the section |
| `NumberRow`, `SliderRow` | the field's, `caption`, `defaultValue`, `keyframe` | dragging the label scrubs |
| `TabBar` | `tabs` { value, label, icon? }, `value`, `onChange` | inside `PanelHeader` |
| `ScrollArea` | `horizontal`, `contentStyle`, `scrollRef`, `onScroll` | |
| `SplitPane`, `Pane` | `axis`, `onResize`; `size`, `minSize`, `maxSize`, `fixed` | |
| `Modal` | `open`, `title`, `onClose`, `size` sm, md, lg, `footer`, `closeLabel` | Escape closes; `closeLabel` names the close button when the footer has a Close too |
| `toast`, `ToastHost` | { title, message, tone, action, timeout }; `bottom` | one host per window; `danger` stays until dismissed |
| `Progress` | `value` 0 to 1, or `null` for unknown | |
| `EmptyState` | `icon`, `title`, `message`, `action` | no `label` |

Number entry reads `1920/2`, `(4+2)*3`, `+=10`, `*=2`, `*2` (from the current value), `120px` and `50%` (of the current value,
unless the unit is %). Shift steps by 10, Alt by a tenth. `factor` shows a stored 0.8 as 80.

Over a mixed value, `+=10` and the arrow keys call `onEach` with a function to apply to every value; a plain number calls
`onChange`. `format` and `parse` give a field its own notation, such as a timecode; what `parse` returns `null` for is
read as above. A change of `scope` (the selection) drops a half-typed number, so that it cannot land on another layer.

## Commands

One list drives the menus, the keys and the palette. `id`, `title` and `run` are required.

```tsx
const commands: StudioCommand[] = [
  { id: "undo", title: "Undo", icon: "undo", shortcut: "mod+z", section: "Edit", enabled: canUndo, run: undo },
  { id: "snap", title: "Snap to edges", shortcut: "n", section: "View", checked: snapping, run: toggleSnapping },
];
```

Call `bindCommands(commands)` once in the window's component; two commands with one key throw. Then
`<CommandMenuBar commands menus>` (also the macOS menu bar), `<CommandMenu commands items trigger>`,
`<CommandContextMenu commands items trigger>` and `<CommandPalette commands open onClose>`. `items` lists ids, `"-"` for a
line and `{ title, icon, items }` for a submenu. The macOS menu bar needs `"application": true` in `nsh.json`'s
capabilities; without it nsh prints a warning and the rest works.

## Example

```tsx
<Panel label="Inspector" style={{ flex: 1 }}>
  <PanelHeader title="Style" />
  <ScrollArea>
    <Section id="transform" title="Transform">
      <PropertyGrid keyframes>
        <NumberRow label="X" value={() => layer().x} unit="px" defaultValue={0} {...undoStep}
          onChange={(x) => patch({ x })} keyframe={{ state: xKey, onToggle: toggleXKey }} />
        <SliderRow label="Opacity" value={() => layer().opacity} min={0} max={1} step={0.01} factor={100} unit="%"
          defaultValue={1} {...undoStep} onChange={(opacity) => patch({ opacity })} />
        <PropertyRow label="Blend">
          <Select label="Blend" options={BLENDS} value={() => layer().blend} onChange={(blend) => patch({ blend })} />
        </PropertyRow>
      </PropertyGrid>
    </Section>
  </ScrollArea>
</Panel>
```

`undoStep` is `{ onBegin, onEnd }`. A new file under `tsx/` must be added to `PREVIEW_FILES` in
`crates/supermotion/src/preview.rs`, or the window fails to load it.
