# Charts, World Maps, Globes & Diagrams

Animated data visualizations, geographic maps/globes, and structured diagrams painted on NSH's `Canvas`. Every component reads reactive props per frame, inherits `<ThemeProvider>` automatically, and produces deterministic frames.

## 1. Charts

Common props (`ChartBaseProps`): `width`, `height` (read at mount; plot must be `>= 40 pt`), `title`, `subtitle`, `caption`, `theme` (`"light" | "dark" | StylePreset | CustomChartPalette`, defaults to `<ThemeProvider>` else `"dark"`), `progress` (`number | () => number` in `0..1`, default `easeOutCubic(frame / 45)`), `valueFormat` (`NumberFormat`), and `legend` (default `true` for 2+ series).

- `NumberFormat`: `{ decimals?, compact?, prefix?, suffix?, percent? }`. `compact` formats `1.2K`, `3.4M`, `5.6B`, `7.8T`.
- Series take up to 8 categorical slots (`theme.palette.series` under `<ThemeProvider>`); a 9th series/slice without explicit `#rrggbb` `color` throws. Named CSS colors and `rgb()` throw on chart colors.
- Compact responsive layout: size charts explicitly (`width`, `height`) to match your grid cell; state the takeaway in `title`, put units in `subtitle`, and hold `>= 3 s` after `progress` reaches `1`.

### Chart Exports

| Export | Key Props | Default Size & Behaviour |
|---|---|---|
| `formatNumber` | `(value: number, format?: NumberFormat) => string` | Comma grouping; `NaN`/`Infinity` -> en dash. |
| `BarChart` | `categories, series, orientation?: "vertical" \| "horizontal", layout?: "grouped" \| "stacked", domain?, valueLabels?` | `960x540`. Grouped or stacked; negative bars hang below 0; `NaN` leaves a gap; auto-thins overlapping labels. |
| `LineChart` | `categories, series, curve?: "linear" \| "smooth", domain?, valueLabels?, endLabels?` | `960x540`. `smooth` uses a monotone spline (zero overshoot); `NaN` breaks line; collision-free end labels up to 4 series. |
| `AreaChart` | `LineChartProps & { stacked?: boolean }` | `960x540`. Fills to 0 or between stacked totals (`NaN` = 0 when stacked). |
| `Sparkline` | `values, width? = 240, height? = 64, color?, theme?, progress?, area?` | `240x64`. Minimal inline trendline without axes. |
| `ScatterChart` | `series: ChartScatterSeries[], xDomain?, yDomain?` | `960x540`. Staggered point pop-in; `NaN` points skipped. |
| `PieChart` | `data: ChartDatum[], donut?: boolean \| number` | `960x540`. Starts at 12 o'clock; `donut={true}` is `0.6` hole; total prints inside holes `>= 56 pt`; min 120 pt diameter. |
| `RaceChart` | `keyframes: Record<string, number>[], periods?, top?, stepFrames? = 45, colors?` | `1280x720`. Continuous re-ranking across keyframes; top 8 peak entities get categorical colors, rest neutral gray. |
| `Gauge` | `value, min?, max?, color?, label?` | `480x340`. Half-circle sweep (`value` outside `min..max` throws). |
| `ProgressRing` | `value (0..1), size? = 240, thickness?, color?, label?, theme?, progress?, valueFormat?` | Square `size`; displays percent unless `label` set. |
| `RadarChart` | `axes (>= 3), series, max?` | `960x640`. Nice scale rings; min 120 pt diameter. |
| `Heatmap` | `rows, columns, values: number[][], mode?: "sequential" \| "diverging", domain?, center? = 0, cellLabels?` | `960x640`. `NaN` draws dashed empty cell; values written up to 60 cells. |
| `Treemap` | `data: ChartDatum[]` | `960x540`. Squarified layout, largest first; zero values skipped. |
| `WordCloud` | `words: CloudWord[] (max 200), seed? = 0` | `960x540`. `CloudWord` is `{ text, value, color? }`. Bigger values get bigger words, placed on a spiral from the middle with no overlap; colours cycle through the palette; zero values skipped. Words that do not fit are left out and named in a `WordCloud: left out` warning. |
| `BubbleChart` | `data: ChartDatum[] (max 200)` | `960x640`. Circle areas follow the values; circles touch without overlapping, largest in the middle. Label and value are written in circles of radius 28 and up; zero values skipped. A value under 1/100,000,000 of the largest is drawn as if it were that much. |
| `Funnel` | `stages: ChartDatum[]` | `960x540`. Ordinal blue ramp with step-over-step conversion column. |
| `AnimatedTable` | `columns: AnimatedTableColumn[], rows: (string \| number)[][], rowHeight?` | `960` wide (height from rows; row/column counts fixed at mount). Numbers count up and right-align. |
| `Axes` | `x: [number, number], y: [number, number], grid?` | `960x640`. Origin-clamped axes with auto-spaced ticks. |
| `FunctionPlot` | `fn: (x) => number, x? = [-5, 5], y?, draw? = true, color?, grid?, samples?` | `960x640`. Adaptive sampling splits at `NaN`, `Infinity`, and poles. |
| `AreaBetween` | `fn: (x) => number, baseline? = 0 (number or function), x? = [-5, 5], y?, interval? = x, bars?, rule? = "left" \| "middle" \| "right", color?, grid?, samples?` | `960x640`. Shades between `fn` and `baseline` over `interval`, sweeping left to right. `bars` (1 to 400) draws a Riemann sum instead, each bar as high as the curve at its `rule` point (default `middle`). |
| `ImplicitPlot` | `fn: (x, y) => number, x? = [-5, 5], y? = [-5, 5], levels? = [0], cells? = 128, color?, grid?` | `960x640`. Draws where `fn` equals each level (1 to 32), traced on a `cells` by `cells` grid (8 to 512). A sign change across a pole is not drawn; features smaller than one cell can be missed. |
| `AngleMarker` | `vertex, from, to` (`[x, y]` in the box), `radius? = 48, label?, rays? = true, color?, width?, height?, theme?, progress?` | `960x640`, transparent. Marks the smaller angle: an arc labelled in degrees, or a square for a right angle (no label). `label=""` hides the label, `rays={false}` draws only the mark. |
| `PlaneTransform` | `matrix: [[a, b], [c, d]], vectors?: { x, y, label?, color? }[] (max 16), extent? = 4` | `960x640`. The grid and the basis vectors `i`, `j` move from where they are to where the matrix sends them; `extent` is the units from the middle to the top edge (max 50). `i` and `j` take two of the palette's 8 colours, so the 7th vector in `vectors` and any after it need a `color`. |
| `ParametricPlot` | `fn: (t) => [x, y], t? = [0, 2π], x?, y?, color?, grid?, samples?` | `960x640`. Arc-length reveal. |
| `VectorField` | `field: (x, y) => [dx, dy], x?, y?, columns? = 16, rows? = 10` | `960x640`. Magnitude-colored arrows growing in raster order. |
| `NumberLine` | `min, max, points?, interval?, color?` | `1280x240`. Open/closed points + thick interval bar. |
| `Matrix` | `rows: (number \| string)[][], cellWidth? = 120, cellHeight? = 96, cellFormat?` | Auto-sized from cell grid (counts fixed at mount). |
| `FlowDiagram` | `nodes: FlowNode[], edges: FlowEdge[], direction?: "horizontal" \| "vertical", nodeWidth?, nodeHeight?` | `1280x640`. Longest-path layered graph; back-edges loop outside; self-loops throw. |

Types: `ChartTheme`, `ChartProgress`, `NumberFormat`, `ChartSeries`, `ChartDatum`, `CloudWord`, `ChartPoint`, `ChartScatterSeries`, `ChartBaseProps`, `PlaneVector`, and `*Props` per chart.

```tsx
<BarChart
  width={860}
  height={460}
  title="Render throughput by backend"
  subtitle="Frames per second, 1080p"
  categories={["CPU 1x", "CPU 8x", "Metal GPU"]}
  series={[{ name: "FPS", values: [18, 92, 310] }]}
  valueLabels
/>
```

### Data from a CSV file

`useCsv(src)` returns `null` until the file is read, then one object per row, keyed by the header names. It settles before frame 0. It reads with the same parser and typing rules as `supermotion batch --data rows.csv`: a bare `true`, `false` or number is typed, a quoted cell stays text, and an empty bare cell is left out of its row. The file is UTF-8, plain or gzipped, up to 32 MB, inside the app folder. `.xlsx` is not read; export it to CSV first.

```tsx
const rows = useCsv("assets/sales.csv");

<>
  {() => {
    const found = rows();
    return found ? (
      <BarChart
        width={860}
        height={460}
        categories={found.map((row) => String(row.month))}
        series={[{ name: "Sales", values: found.map((row) => Number(row.sales)) }]}
      />
    ) : null;
  }}
</>
```

## 2. World Maps & Spinning Globes

Country outlines use public-domain Natural Earth 1:110m data (`tsx/geo-data.ts`: `GEO_DATA_UNIT_DEGREES`, `GEO_COUNTRY_DATA`, 176 countries keyed by ISO A2 plus `TW`, `XS`, `XK`) plus built-in microstate point hubs (`GEO_MICROSTATE_DATA`: `GeoMicrostate` entries such as `SG`, `HK`, `MT`, `BH`, `MC`, drawn automatically as hub dots when passed in `highlight` or `values`). Antimeridian rings unwrap seamlessly without vertical seam lines.

Shared map props: `projection` (`"equirectangular" | "mercator" | "robinson" | "orthographic"`), `center` (`[lon, lat]`), `rotate` (degrees), `scale` (default `1`), `highlight` (`Record<code, "#rrggbb">`), `values` (`Record<code, number>`), `domain`, `theme` (`"dark" | "light" | StylePreset | Partial<GeoTheme>`, inherits `<ThemeProvider>`), `colors` (merged over theme), `stroke` (default `0.7`), `graticule` (`boolean | degrees`), `draw` (`0..1` or accessor, default west-to-east over 45 f).

| Export | Signature / Props | Notes |
|---|---|---|
| `WorldMap` | `projection?, center?, rotate?, scale?, width? = 960, height? = 540, highlight?, values?, domain?, theme?, colors?, stroke?, graticule?, draw?, children?` | Flat world map; wraps `MapRoute`, `MapPin`, `MapLabel`. Unknown country code or non-`#rrggbb` color throws. |
| `Globe` | `size? = 560, spin? = 0, tilt? = 15 (-90..90), rotate?, scale?, graticule? = 15, atmosphere? = true, highlight?, values?, domain?, theme?, colors?, stroke?, draw?, children?` | Orthographic sphere with back-face horizon culling and optional atmospheric glow. |
| `MapRoute` | `from: [lon, lat], to: [lon, lat]` or `points: [lon, lat][]` (2 to 20,000), `progress?, curve?: "great-circle" \| "arc", dash?, marker?: "plane" \| "dot", color?, width?` | Child of `WorldMap`/`Globe`. Handles antimeridian crossings. With `points`, `progress` is the share of the distance travelled and `curve` applies to each leg, so on a dense track `"arc"` draws many small humps, not one arc. |
| `parseGpx` | `(text: string) => [lon, lat][]` | The track points of a GPX file, or its route points when it has no track. Waypoints are ignored. A bad file throws and names the problem. |
| `MapPin` | `at: [lon, lat], label?, color?, size?, delay?, progress?` | Bouncing drop pin (24 f); flips label below tip near top edge; hides on far side of globe. |
| `MapLabel` | `at: [lon, lat], text, color?, size?, delay?, progress?` | Fading dot + text label. |
| `MapZoom` | `to: countryCode \| MapBox, at?, durationInFrames? = 60, children?` | Wraps `WorldMap`/`Globe` to smoothly center & zoom into a country's main polygon or `[minLon, minLat, maxLon, maxLat]`. |
| `countryCodes` | `readonly string[]` | All 176 country codes + microstate hub codes (`SG`, `HK`, etc.). |
| `countryName` | `(code: string) => string` | Display name for code; throws if unknown. |
| `project` | `(lonlat: [lon, lat], options: ProjectOptions) => MapPoint` | Same projection math (`{ x, y, visible }`) used by maps. |
| `greatCircle` | `(from, to, count: number) => [lon, lat][]` | `count + 1` shortest-path waypoints. |
| `geoContours` | `(geojson, { center?: [lon, lat], scale? }) => GeoContour[]`, each `GeoContour` a `{ properties, contours }` | The `Polygon` and `MultiPolygon` features of a GeoJSON object as flat rings for `<Extrude3D>`, holes included; other features are skipped. `x` is east and `y` north, in metres from `center` (default: the middle of the data) times `scale` (default `1`). The projection is local, so use it for a city or a region. Lay the blocks flat with `rotation={[-90, 0, 0]}`. |

```tsx
<WorldMap
  projection="robinson"
  width={960}
  height={520}
  highlight={{ US: "#38bdf8", GB: "#38bdf8", SG: "#f59e0b", JP: "#38bdf8" }}
  graticule={15}
>
  <MapRoute from={[-74, 40.7]} to={[103.8, 1.35]} curve="arc" marker="dot" progress={() => Math.min(1, frame() / 45)} />
  <MapPin at={[103.8, 1.35]} label="Singapore" delay={20} />
</WorldMap>
```

### A run or trip from a GPX file

Put the file in the app folder and read it with `useTextFile`:

```tsx
const gpx = useTextFile("run.gpx");
return (
  <View style={{ width: 960, height: 540 }}>
    {gpx() === null ? null : (
      <WorldMap draw={1} width={960} height={540} center={[-0.12, 51.506]} scale={3000}>
        <MapRoute points={parseGpx(gpx()!)} marker="dot" />
      </WorldMap>
    )}
  </View>
);
```

The map draws coastlines and country borders only, no streets, so a short route shows on a plain background. A track with more than 20,000 points has to be thinned first, for example `parseGpx(text).filter((_, index) => index % 4 === 0)`.

## 3. Structured Diagrams

All diagrams take `width`, `height`, `progress` (`number | () => number`), and `theme` (`GeoThemeInput`, inherits `<ThemeProvider>`). Colors must be `#rrggbb`.

| Export | Key Props | Default Size & Behaviour |
|---|---|---|
| `FlowChart` | `nodes: FlowChartNode[], edges: FlowChartEdge[], layout?: "dagre-like" \| "grid", direction?: "TB" \| "LR"` | `1280x720`. Longest-path ranks + barycentre ordering + edge routing around skipped ranks; self-loops throw. |
| `OrgChart` | `root: OrgChartNode` (`{ name, title?, color?, children? }`) | `1280x720`. Tidy tree with elbow connectors in depth order; cards widen up to 320 pt. |
| `MindMap` | `root: MindMapNode` (`{ label, color?, children? }`) | `1280x720`. Radial leaf-weighted layout with collision resolution and auto-contrast root ink. |
| `Sankey` | `nodes: SankeyNode[], links: SankeyLink[]` (`value > 0`) | `1280x720`. Left-to-right ribbon reveal; cycles or empty nodes throw. |
| `NetworkGraph` | `nodes: NetworkNode[], edges: NetworkEdge[], seed? = 1` | `1280x720`. Seeded Fruchterman-Reingold per connected component + label collision push; negative weight or self-loop throws. |
| `Gantt` | `tasks: GanttTask[]` (`{ label, start, end, color?, complete? }`), `domain?, now?, unit?` | `1280x720`. Row-ordered bars with dashed `now` marker (`complete` in `0..1`). |
| `VennDiagram` | `sets: VennSet[]` (2 or 3 sets: `{ label, items?, color? }`) | `960x640`. Places shared items in exact overlap regions (caps at 5 + count); auto-fits set labels inside canvas. |
| `Pyramid` | `levels: PyramidLevel[]` (top first: `{ label, description?, color? }`) | `960x640`. Rising bands with right-aligned leader labels. |
| `CycleDiagram` | `steps, center?, active?: number \| (() => number)` | `960x720`. Clockwise circular steps with reactive `active` highlight. |
| `Isometric` | `bars: IsoBar[]` (`{ x, y, height, color?, label? }`) | `960x640`. Back-to-front isometric bar grid; hides occluded labels automatically. |

Types: `GeoTheme`, `GeoThemeInput`, `GeoProgress`, `MapProjection`, `MapPoint`, `ProjectOptions`, `MapBox`, `MapCurve`, `MapView`, `GeoMicrostate`, `WorldMapProps`, `GlobeProps`, `MapRouteEnds`, `MapRouteProps`, `MapPinProps`, `MapLabelProps`, `MapZoomProps`, `FlowChartNode`, `FlowChartEdge`, `FlowChartProps`, `OrgChartNode`, `OrgChartProps`, `MindMapNode`, `MindMapProps`, `SankeyNode`, `SankeyLink`, `SankeyProps`, `NetworkNode`, `NetworkEdge`, `NetworkGraphProps`, `GanttTask`, `GanttProps`, `VennSet`, `VennDiagramProps`, `PyramidLevel`, `PyramidProps`, `CycleDiagramProps`, `IsoBar`, `IsometricProps`.
