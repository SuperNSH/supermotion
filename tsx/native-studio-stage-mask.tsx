import { computed, ShaderEffect, View, shadersAvailable, type JSX, type ShaderUniform, type ViewStyle } from "nsh";

import { BLUR_SOURCE, LOOK_SOURCE, SHADOW_SOURCE, castShadows, hasColorFilters, lookUniforms, maskArea, shadowPasses, shadowUniforms, spillOf, type Area } from "./native-studio-stage-look";
import { blurStyle, dropShadowCss, filterStyle } from "./native-studio-stage-style";
import { castsAsAWhole, clamp, type PlacedLayer, type StudioLayer, type StudioMask, type StudioShadow } from "./native-studio-state";

export type Rect = { left: number; top: number; width: number; height: number };

export type LookPlan =
  | { kind: "none" }
  | { kind: "clip"; box: Rect; path: string }
  | { kind: "gradient"; box: Rect; images: string[] }
  | { kind: "shader"; box: Rect; uniforms: Record<string, ShaderUniform>; blur: number };

export type LookSize = { width: number; height: number; blur: number; captured: boolean };

const INVERTED_REACH = 256;
const FEATHER_REACH = 1.5;
const EDGE_SIGMAS = 2.75;
const EDGE_STOPS = 8;
const HARD_EDGE = 0.25;
const FILL: ViewStyle = { position: "absolute", left: 0, top: 0, right: 0, bottom: 0 };

function normal(x: number): number {
  const t = 1 / (1 + 0.2316419 * Math.abs(x));
  const tail = 0.39894228 * Math.exp((-x * x) / 2) * t * (0.31938153 + t * (-0.356563782 + t * (1.781477937 + t * (-1.821255978 + t * 1.330274429))));
  return x >= 0 ? 1 - tail : tail;
}

function black(alpha: number): string {
  return `rgba(0, 0, 0, ${Number(clamp(alpha, 0, 1).toFixed(3))})`;
}

function edgePositions(at: number, sigma: number): number[] {
  return Array.from({ length: EDGE_STOPS * 2 + 1 }, (_, index) => at + ((index - EDGE_STOPS) / EDGE_STOPS) * EDGE_SIGMAS * sigma);
}

function boxGradient(direction: "90deg" | "180deg", from: number, to: number, feather: number): string {
  const sigma = Math.max(feather / 2, HARD_EDGE / EDGE_SIGMAS);
  const positions = [...edgePositions(from, sigma), ...edgePositions(to, sigma)].sort((a, b) => a - b);
  const stops = positions.map((at) => `${black(normal((at - from) / sigma) - normal((at - to) / sigma))} ${at.toFixed(2)}px`);
  return `linear-gradient(${direction}, ${stops.join(", ")})`;
}

function ellipsePlan(area: Area, width: number, height: number, mask: StudioMask): LookPlan {
  const rx = Math.max((area.right - area.left) / 2, 0.01);
  const ry = Math.max((area.bottom - area.top) / 2, 0.01);
  const [cx, cy] = [(area.left + area.right) / 2, (area.top + area.bottom) / 2];
  const radius = Math.sqrt(rx * ry);
  const sigma = Math.max(mask.feather / 2, HARD_EDGE / EDGE_SIGMAS);
  const farthest = Math.max(Math.max(cx, width - cx) / rx, Math.max(cy, height - cy) / ry);
  const reach = Math.max(1 + (EDGE_SIGMAS * sigma) / radius, mask.invert ? farthest : 0);
  const stops = edgePositions(radius, sigma)
    .filter((at) => at >= 0)
    .map((at) => {
      const inside = normal((radius - at) / sigma);
      return `${black(mask.invert ? 1 - inside : inside)} ${((at / radius / reach) * 100).toFixed(2)}%`;
    });
  return { kind: "gradient", box: { left: cx - rx * reach, top: cy - ry * reach, width: rx * reach * 2, height: ry * reach * 2 }, images: [`radial-gradient(ellipse closest-side, ${stops.join(", ")})`] };
}

function overflowOf(area: Area, width: number, height: number, feather: number): number {
  return Math.ceil(clamp(Math.max(-area.left, -area.top, area.right - width, area.bottom - height) + feather * FEATHER_REACH, 0, INVERTED_REACH));
}

function padded(width: number, height: number, pad: number): Rect {
  return { left: 0 - pad, top: 0 - pad, width: width + pad * 2, height: height + pad * 2 };
}

export function lookPlan(layer: StudioLayer, size: LookSize, shaders: boolean): LookPlan {
  const { mask } = layer;
  const { width, height } = size;
  const colored = shaders && hasColorFilters(layer);
  const area = mask === null ? null : maskArea(mask, width, height);
  const plain = mask === null || (mask.shape === "rect" && mask.feather === 0 && !mask.invert);
  const inShader = mask !== null || size.captured;
  if (shaders && (colored || !plain || (size.captured && (size.blur > 0 || castShadows(layer).length > 0)))) {
    const blur = inShader ? size.blur : 0;
    const spill = spillOf(layer, blur);
    const pad = area === null || mask === null || mask.invert ? spill : Math.min(spill, overflowOf(area, width, height, mask.feather));
    return { kind: "shader", box: padded(width, height, pad), uniforms: lookUniforms(layer, width, height, pad), blur };
  }
  if (mask === null || area === null) return { kind: "none" };
  if (mask.shape === "ellipse") return ellipsePlan(area, width, height, mask);
  if (mask.invert) return { kind: "none" };
  const pad = overflowOf(area, width, height, mask.feather);
  if (mask.feather === 0) {
    const insets = [area.top + pad, width + pad - area.right, height + pad - area.bottom, area.left + pad].map((value) => `${Number(value.toFixed(2))}px`);
    const radius = Math.min(mask.radius, (area.right - area.left) / 2, (area.bottom - area.top) / 2);
    return { kind: "clip", box: padded(width, height, pad), path: `inset(${insets.join(" ")} round ${Number(radius.toFixed(2))}px)` };
  }
  return {
    kind: "gradient",
    box: padded(width, height, pad),
    images: [boxGradient("90deg", area.left + pad, area.right + pad, mask.feather), boxGradient("180deg", area.top + pad, area.bottom + pad, mask.feather)],
  };
}

function BlurPass(props: { along: () => [number, number, number, number]; children: JSX.Element }) {
  return (
    <ShaderEffect source={BLUR_SOURCE} uniforms={{ along: props.along() }} style={FILL}>
      {props.children}
    </ShaderEffect>
  );
}

function ShadowPasses(props: { testID: string; passes: () => StudioShadow[][]; children: JSX.Element }) {
  const last = () => props.passes().length - 1;
  return (
    <If when={last() >= 0} else={props.children}>
      {() => (
        <ShaderEffect testID={last() === 0 ? props.testID : `${props.testID}-${last()}`} source={SHADOW_SOURCE} uniforms={shadowUniforms(props.passes()[last()] ?? [])} style={FILL}>
          <ShadowPasses testID={props.testID} passes={() => props.passes().slice(0, -1)}>
            {props.children}
          </ShadowPasses>
        </ShaderEffect>
      )}
    </If>
  );
}

// why: AppKit paints only the last drop-shadow of a filter list, so each shadow gets a view of its own.
export function DropShadows(props: { layer: () => StudioLayer; align: () => ViewStyle["justifyContent"]; children: JSX.Element }) {
  const shadows = computed(() => (castsAsAWhole(props.layer()) ? props.layer().shadows : []));
  return <DropShadow testID={() => `overlay-drop-${props.layer().id}`} shadows={shadows} align={props.align}>{props.children}</DropShadow>;
}

function DropShadow(props: { testID: () => string; shadows: () => readonly StudioShadow[]; align: () => ViewStyle["justifyContent"]; children: JSX.Element }) {
  const last = () => props.shadows().at(-1);
  return (
    <If when={last()} else={props.children}>
      {(shadow) => (
        <View testID={`${props.testID()}-${props.shadows().length}`} style={{ width: "100%", height: "100%", justifyContent: props.align(), filter: dropShadowCss(shadow()) }}>
          <DropShadow testID={props.testID} shadows={() => props.shadows().slice(0, -1)} align={props.align}>
            {props.children}
          </DropShadow>
        </View>
      )}
    </If>
  );
}

export function needsLook(layer: StudioLayer, blur: number, captured: boolean): boolean {
  return layer.mask !== null || (shadersAvailable() && (hasColorFilters(layer) || (captured && (blur > 0 || castShadows(layer).length > 0))));
}

export function LookBox(props: {
  layer: () => StudioLayer;
  placed: () => PlacedLayer;
  hasVideo: () => boolean;
  captured: boolean;
  align: () => ViewStyle["justifyContent"];
  children: (captured: boolean) => JSX.Element;
}) {
  // why: AppKit's renderInContext, which feeds a ShaderEffect, leaves AVPlayerLayer pictures out, so a layer that holds a video keeps to layer masks.
  const shaders = () => shadersAvailable() && !props.hasVideo();
  const blur = () => props.layer().blur + props.placed().blur;
  const plan = () => lookPlan(props.layer(), { width: props.placed().width, height: props.placed().height, blur: blur(), captured: props.captured }, shaders());
  const testID = () => `overlay-mask-${props.layer().id}`;
  const outer = (box: Rect): ViewStyle => ({ position: "absolute", ...box });
  const inner = (box: Rect): ViewStyle => ({ position: "absolute", left: -box.left, top: -box.top, width: props.placed().width, height: props.placed().height, justifyContent: props.align() });
  const kind = () => plan().kind;
  const clip = () => plan() as Extract<LookPlan, { kind: "clip" }>;
  const gradient = () => plan() as Extract<LookPlan, { kind: "gradient" }>;
  const shader = () => plan() as Extract<LookPlan, { kind: "shader" }>;
  const inside = (): ViewStyle | undefined => {
    const style = filterStyle(props.layer(), blur());
    return style.filter === undefined ? undefined : style;
  };
  const around = (): ViewStyle | undefined => (kind() !== "shader" || shader().blur > 0 || blur() === 0 ? undefined : blurStyle(blur()));
  const content = () => (
    <FilterBox testID={`overlay-filter-${props.layer().id}`} style={inside} align={props.align}>
      <DropShadows layer={props.layer} align={props.align}>
        {props.children(props.captured)}
      </DropShadows>
    </FilterBox>
  );
  const picture = () => (
    <ShadowPasses testID={`overlay-shadow-${props.layer().id}`} passes={() => shadowPasses(props.layer())}>
      <View style={inner(shader().box)}>{props.children(true)}</View>
    </ShadowPasses>
  );
  return (
    <FilterBox testID={`overlay-blur-${props.layer().id}`} style={around} align={props.align}>
      <If when={kind() === "none"}>{content}</If>
      <If when={kind() === "clip"}>
        {() => (
          <View testID={testID()} style={{ ...outer(clip().box), clipPath: clip().path }}>
            <View style={inner(clip().box)}>{content()}</View>
          </View>
        )}
      </If>
      <If when={kind() === "gradient"}>
        {() => (
          <View testID={testID()} style={{ ...outer(gradient().box), maskImage: gradient().images[0] }}>
            <View style={{ ...FILL, maskImage: gradient().images[1] }}>
              <View style={inner(gradient().box)}>{content()}</View>
            </View>
          </View>
        )}
      </If>
      <If when={kind() === "shader"}>
        {() => (
          <ShaderEffect testID={testID()} source={LOOK_SOURCE} uniforms={shader().uniforms} style={outer(shader().box)}>
            <If when={shader().blur > 0} else={picture()}>
              {() => (
                <BlurPass along={() => [0, shader().blur, 0, 0]}>
                  <BlurPass along={() => [shader().blur, 0, 0, 0]}>{picture()}</BlurPass>
                </BlurPass>
              )}
            </If>
          </ShaderEffect>
        )}
      </If>
    </FilterBox>
  );
}

function FilterBox(props: { testID: string; style: () => ViewStyle | undefined; align: () => ViewStyle["justifyContent"]; children: JSX.Element }) {
  return (
    <If when={props.style() !== undefined} else={props.children}>
      {() => (
        <View testID={props.testID} style={{ width: "100%", height: "100%", justifyContent: props.align(), ...props.style() }}>
          {props.children}
        </View>
      )}
    </If>
  );
}
