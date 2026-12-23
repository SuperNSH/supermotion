import { Scroll, Storage, Text, View, context, reduceMotion, signal, type JSX, type ScrollProps, type ViewStyle } from "nsh";
import { Button as Pressable, Collapsible, Dialog, Progress as ProgressBase, ResizablePanel, ResizablePanelGroup, Tab, Tabs, Toast, ToastManager, ToastStack } from "nsh/base";

import { Button, IconButton, KeyframeToggle, ResetDot, hint, type KeyframeSlot } from "./native-studio-buttons";
import { NumberField, SliderField, scrub, type NumberFieldProps, type ScrubHandlers, type SliderProps } from "./native-studio-fields";
import { Icon, type IconName } from "./native-studio-icons";
import { numberModel } from "./native-studio-number";
import { DISABLED_OPACITY, LABEL_WIDTH, MOTION, PANEL_HEADER_HEIGHT, RADIUS, ROW_HEIGHT, SPACE, TYPE, UI, focusRing, live, popupSurface, type Live } from "./native-studio-theme";

export function Panel(props: { label?: string; children?: JSX.Element; style?: ViewStyle; testID?: string }) {
  return (
    <View testID={props.testID} role={props.label === undefined ? undefined : "region"} accessibilityLabel={props.label} style={{ backgroundColor: UI.panel, overflow: "hidden", minWidth: 0, minHeight: 0, ...props.style }}>
      {props.children}
    </View>
  );
}

export function PanelHeader(props: { title?: string; children?: JSX.Element; actions?: JSX.Element }) {
  return (
    <View style={{ height: PANEL_HEADER_HEIGHT, flexShrink: 0, flexDirection: "row", alignItems: "center", gap: SPACE.xs, paddingLeft: SPACE.lg, paddingRight: SPACE.sm, borderBottomWidth: 1, borderBottomColor: UI.line }}>
      {props.title === undefined ? null : (
        <Text role="header" style={{ ...TYPE.strong, color: UI.text, numberOfLines: 1 }}>
          {props.title}
        </Text>
      )}
      <View style={{ flexGrow: 1, flexShrink: 1, minWidth: 0, alignSelf: "stretch", flexDirection: "row", alignItems: "center", gap: SPACE.xs }}>{props.children}</View>
      {props.actions}
    </View>
  );
}

const SECTIONS_KEY = "supermotion.studio.sections";
const sections = signal<Readonly<Record<string, boolean>>>({});
let sectionsRead = false;

function readSections(): void {
  if (sectionsRead) return;
  sectionsRead = true;
  void Storage.getItem(SECTIONS_KEY)
    .then((text) => {
      const saved: unknown = text === null ? null : JSON.parse(text);
      if (typeof saved === "object" && saved !== null) sections.set({ ...(saved as Record<string, boolean>), ...sections() });
    })
    .catch(() => {});
}

export function sectionOpen(id: string, initially = true): boolean {
  return sections()[id] ?? initially;
}

export function setSectionOpen(id: string, open: boolean): void {
  sections.update((all) => ({ ...all, [id]: open }));
  void Storage.setItem(SECTIONS_KEY, JSON.stringify(sections())).catch(() => {});
}

export function Section(props: { id: string; title: string; defaultOpen?: boolean; expanded?: Live<boolean>; actions?: JSX.Element; children?: JSX.Element }) {
  readSections();
  const open = () => live(props.expanded ?? false) || sectionOpen(props.id, props.defaultOpen ?? true);
  return (
    <Collapsible
      open={open()}
      style={{ borderBottomWidth: 1, borderBottomColor: UI.line }}
      content={<View style={{ paddingLeft: SPACE.lg, paddingRight: SPACE.sm, paddingBottom: SPACE.lg, gap: SPACE.xs }}>{props.children}</View>}
    >
      <View style={{ height: 32, flexDirection: "row", alignItems: "center", paddingLeft: SPACE.xs, paddingRight: SPACE.sm, gap: SPACE.xs }}>
        <Pressable
          testID={`section-${props.id}`}
          accessibilityLabel={props.title}
          expanded={open()}
          onPress={() => setSectionOpen(props.id, !open())}
          style={{ flexGrow: 1, flexShrink: 1, height: 24, flexDirection: "row", alignItems: "center", gap: SPACE.xs, paddingHorizontal: SPACE.xs, borderRadius: RADIUS.sm }}
          hoverStyle={{ backgroundColor: UI.raised }}
          focusVisibleStyle={focusRing(0)}
        >
          <Icon name={() => (open() ? "chevronDown" : "chevronRight")} size={12} color={() => UI.textTertiary} />
          <Text style={{ ...TYPE.strong, color: UI.text, numberOfLines: 1 }}>{props.title}</Text>
        </Pressable>
        {props.actions}
      </View>
    </Collapsible>
  );
}

type Grid = { labelWidth: number; keyframes: boolean };

const GridContext = context<Grid>({ labelWidth: LABEL_WIDTH, keyframes: false });
const KEYFRAME_COLUMN = 40;

export function PropertyGrid(props: { labelWidth?: number; keyframes?: boolean; children?: JSX.Element }) {
  return (
    <GridContext.Provider value={{ labelWidth: props.labelWidth ?? LABEL_WIDTH, keyframes: props.keyframes ?? false }}>
      <View style={{ gap: SPACE.xs }}>{props.children}</View>
    </GridContext.Provider>
  );
}

export type RowExtras = {
  changed?: Live<boolean>;
  onReset?: () => void;
  keyframe?: KeyframeSlot;
  disabled?: Live<boolean>;
};

export function PropertyRow(props: RowExtras & { label: string; caption?: string; scrub?: ScrubHandlers; tooltip?: string; children?: JSX.Element }) {
  const grid = GridContext();
  const off = () => live(props.disabled ?? false);
  return (
    <View style={{ minHeight: ROW_HEIGHT, flexDirection: "row", alignItems: "center" }}>
      <View
        {...props.scrub}
        importantForAccessibility="no-hide-descendants"
        tooltip={props.tooltip === undefined ? undefined : hint(() => props.tooltip ?? "")}
        style={{ width: grid.labelWidth, height: ROW_HEIGHT, flexShrink: 0, justifyContent: "center", cursor: props.scrub === undefined || off() ? "default" : "ew-resize" }}
      >
        <Text style={{ ...TYPE.small, color: UI.textSecondary, opacity: off() ? DISABLED_OPACITY : 1, numberOfLines: 1 }}>{props.caption ?? props.label}</Text>
      </View>
      <View style={{ flexGrow: 1, flexShrink: 1, flexBasis: 0, minWidth: 0, flexDirection: "row", alignItems: "center", gap: SPACE.xs }}>{props.children}</View>
      <ResetDot label={props.label} changed={props.changed ?? false} disabled={props.disabled} onReset={() => props.onReset?.()} />
      {grid.keyframes ? (
        <View style={{ width: KEYFRAME_COLUMN, flexShrink: 0, alignItems: "center" }}>{props.keyframe === undefined ? null : <KeyframeToggle {...props.keyframe} label={props.label} disabled={props.disabled} />}</View>
      ) : null}
    </View>
  );
}

type RowDefault = { caption?: string; defaultValue?: number };

function resetTo(props: { value: Live<number | null>; onChange: (value: number) => void; defaultValue?: number }): Pick<RowExtras, "changed" | "onReset"> {
  const initial = props.defaultValue;
  if (initial === undefined) return {};
  return { changed: () => live<number | null>(props.value) !== initial, onReset: () => props.onChange(initial) };
}

export function NumberRow(props: NumberFieldProps & RowDefault & { keyframe?: KeyframeSlot }) {
  const model = numberModel(props);
  return (
    <PropertyRow label={props.label} caption={props.caption} scrub={scrub(model, props).handlers} keyframe={props.keyframe} disabled={props.disabled} {...resetTo(props)}>
      <NumberField {...props} model={model} grow />
    </PropertyRow>
  );
}

export function SliderRow(props: SliderProps & RowDefault & { keyframe?: KeyframeSlot }) {
  const model = numberModel(props);
  return (
    <PropertyRow label={props.label} caption={props.caption} scrub={scrub(model, props).handlers} keyframe={props.keyframe} disabled={props.disabled} {...resetTo(props)}>
      <SliderField {...props} model={model} />
    </PropertyRow>
  );
}

export type TabOption<T extends string> = { value: T; label: string; icon?: IconName };

export function TabBar<T extends string>(props: { label: string; tabs: readonly TabOption<T>[]; value: Live<T>; onChange: (value: T) => void }) {
  const on = (tab: TabOption<T>) => live<T>(props.value) === tab.value;
  return (
    <Tabs accessibilityLabel={props.label} orientation="horizontal" style={{ flexDirection: "row", alignSelf: "stretch", alignItems: "stretch", flexShrink: 1, minWidth: 0 }} indicatorStyle={{ bottom: 0, height: 2, borderRadius: 1, marginHorizontal: SPACE.md, backgroundColor: UI.accent }}>
      {props.tabs.map((tab) => (
        <Tab
          testID={`tab-${tab.value}`}
          accessibilityLabel={tab.label}
          selected={on(tab)}
          onPress={() => {
            if (!on(tab)) props.onChange(tab.value);
          }}
          style={{ flexDirection: "row", alignItems: "center", justifyContent: "center", gap: SPACE.sm, flexShrink: 1, minWidth: 0, paddingHorizontal: SPACE.sm, borderRadius: RADIUS.sm }}
          focusVisibleStyle={focusRing(-3)}
        >
          {tab.icon === undefined ? null : <Icon name={tab.icon} size={14} color={() => (on(tab) ? UI.text : UI.textTertiary)} />}
          <Text style={{ ...TYPE.body, fontWeight: 500, color: on(tab) ? UI.text : UI.textTertiary, numberOfLines: 1 }}>{tab.label}</Text>
        </Tab>
      ))}
    </Tabs>
  );
}

export function ScrollArea(props: { children?: JSX.Element; horizontal?: boolean; style?: ViewStyle; contentStyle?: ViewStyle; testID?: string; scrollRef?: ScrollProps["ref"]; onScroll?: ScrollProps["onScroll"] }) {
  const thumb = () => ({ borderRadius: 3, backgroundColor: UI.scrollThumb });
  return (
    <Scroll
      ref={props.scrollRef}
      testID={props.testID}
      horizontal={props.horizontal ?? false}
      bounces={false}
      onScroll={props.onScroll}
      scrollbar={{ mode: "hover", minThumbLength: 28, vertical: { style: { width: 10, padding: 2 }, thumbStyle: { ...thumb(), width: 6 } }, horizontal: { style: { height: 10, padding: 2 }, thumbStyle: { ...thumb(), height: 6 } } }}
      style={{ flexGrow: 1, flexShrink: 1, minHeight: 0, minWidth: 0, ...props.style }}
      contentStyle={props.contentStyle}
    >
      {props.children}
    </Scroll>
  );
}

export const Pane = ResizablePanel;

export function SplitPane(props: { axis?: "horizontal" | "vertical"; label: string; children?: JSX.Element; onResize?: (sizes: number[]) => void }) {
  const across = props.axis === "vertical";
  return (
    <ResizablePanelGroup
      axis={props.axis ?? "horizontal"}
      handleAccessibilityLabel={props.label}
      onResize={(e) => props.onResize?.(e.sizes)}
      handleStyle={across ? { height: 1, backgroundColor: UI.line } : { width: 1, backgroundColor: UI.line }}
      renderHandle={(handle) => (
        <View
          style={{
            position: "absolute",
            backgroundColor: handle.state === "idle" ? "transparent" : UI.accent,
            ...(across ? { left: 0, right: 0, top: -1, height: 3 } : { top: 0, bottom: 0, left: -1, width: 3 }),
          }}
        />
      )}
    >
      {props.children}
    </ResizablePanelGroup>
  );
}

export function EmptyState(props: { icon: IconName; title: string; message?: string; action?: JSX.Element }) {
  return (
    <View style={{ flexGrow: 1, alignItems: "center", justifyContent: "center", gap: SPACE.sm, padding: SPACE.xxl }}>
      <Icon name={props.icon} size={28} color={() => UI.textTertiary} />
      <Text style={{ ...TYPE.strong, color: UI.textSecondary, textAlign: "center", marginTop: SPACE.xs }}>{props.title}</Text>
      {props.message === undefined ? null : <Text style={{ ...TYPE.small, color: UI.textTertiary, textAlign: "center", maxWidth: 240 }}>{props.message}</Text>}
      {props.action === undefined ? null : <View style={{ marginTop: SPACE.sm }}>{props.action}</View>}
    </View>
  );
}

export function Progress(props: { label: string; value: Live<number | null>; showValue?: boolean; testID?: string }) {
  const share = () => live<number | null>(props.value);
  const percent = () => Math.round(Math.min(1, Math.max(0, share() ?? 0)) * 100);
  return (
    <ProgressBase
      testID={props.testID}
      accessibilityLabel={props.label}
      value={percent()}
      indeterminate={share() === null}
      style={{ flexDirection: "row", alignItems: "center", gap: SPACE.md, flexGrow: 1 }}
      trackStyle={{ flexGrow: 1, height: 4, borderRadius: 2, backgroundColor: UI.pressed, overflow: "hidden" }}
      indicatorStyle={{ height: 4, borderRadius: 2, backgroundColor: UI.accent, ...(share() === null ? (reduceMotion() ? { width: "100%" } : { width: "100%", animationName: "pulse", animationDuration: 1200, animationIterationCount: "infinite" }) : {}) }}
    >
      {props.showValue === false || share() === null ? null : <Text style={{ ...TYPE.small, fontVariant: ["tabular-nums"], color: UI.textSecondary, width: 32, textAlign: "right" }}>{`${percent()}%`}</Text>}
    </ProgressBase>
  );
}

const MODAL_WIDTH = { sm: 360, md: 520, lg: 760 } as const;

export function Modal(props: { open: Live<boolean>; title: string; onClose: () => void; size?: keyof typeof MODAL_WIDTH; closeLabel?: string; footer?: JSX.Element; children?: JSX.Element; testID?: string }) {
  return (
    <Dialog
      testID={props.testID}
      open={live(props.open)}
      animation={reduceMotion() ? "none" : "fade"}
      accessibilityLabel={props.title}
      onOpenChange={(e) => {
        if (!e.open) props.onClose();
      }}
      backdropStyle={{ backgroundColor: UI.scrim }}
      backdropTestID={props.testID === undefined ? undefined : `${props.testID}-backdrop`}
      style={{ ...popupSurface(), margin: "auto", width: MODAL_WIDTH[props.size ?? "md"], maxWidth: "92%", maxHeight: "86%", overflow: "hidden" }}
    >
      <View style={{ height: 44, flexDirection: "row", alignItems: "center", paddingLeft: SPACE.xl, paddingRight: SPACE.md }}>
        <Text role="header" style={{ ...TYPE.title, flexGrow: 1, flexShrink: 1, color: UI.text, numberOfLines: 1 }}>
          {props.title}
        </Text>
        <IconButton icon="close" label={props.closeLabel ?? "Close"} shortcut="escape" onPress={props.onClose} />
      </View>
      <View style={{ flexShrink: 1, minHeight: 0, paddingHorizontal: SPACE.xl, paddingBottom: SPACE.xl }}>{props.children}</View>
      {props.footer === undefined ? null : (
        <View style={{ flexDirection: "row", justifyContent: "flex-end", gap: SPACE.md, paddingHorizontal: SPACE.xl, paddingVertical: SPACE.lg, borderTopWidth: 1, borderTopColor: UI.line }}>{props.footer}</View>
      )}
    </Dialog>
  );
}

export type ToastTone = "info" | "success" | "warning" | "danger";
export type ToastMessage = { title: string; message?: string; tone?: ToastTone; action?: { label: string; run: () => void }; timeout?: number | null };

const TOAST_ICON: Record<ToastTone, IconName> = { info: "info", success: "check", warning: "warning", danger: "error" };
const TOAST_TIMEOUT = 5000;
const TOAST_TICK = 100;
const TOASTS_SHOWN = 4;
const TOAST_WIDTH = 320;

type LiveToast = { id: string; status: "starting" | "present" | "ending"; message: ToastMessage };

const toasts = signal<readonly LiveToast[]>([]);
const messages = new Map<string, ToastMessage>();
let manager: ToastManager | null = null;
let ticking: number | null = null;
let paused = false;
let toastCount = 0;

function toastManager(): ToastManager {
  manager ??= new ToastManager({ duration: reduceMotion() ? 0 : MOTION.slow, exitDuration: reduceMotion() ? 0 : MOTION.base });
  return manager;
}

function showToasts(): void {
  toasts.set(
    toastManager()
      .visible(TOASTS_SHOWN)
      .flatMap((entry) => {
        const message = messages.get(entry.id);
        return message === undefined ? [] : [{ id: entry.id, status: entry.status, message }];
      }),
  );
}

function tick(): void {
  const advanced = toastManager().advance(paused);
  for (const gone of advanced.removed) messages.delete(gone.id);
  if (advanced.changed) showToasts();
  if (toastManager().isEmpty() && ticking !== null) {
    clearInterval(ticking);
    ticking = null;
  }
}

export function toast(message: ToastMessage): string {
  toastCount += 1;
  const id = `toast-${toastCount}`;
  messages.set(id, message);
  toastManager().push(id, null, { timeout: message.timeout === undefined ? (message.tone === "danger" ? null : TOAST_TIMEOUT) : message.timeout });
  showToasts();
  ticking ??= setInterval(tick, TOAST_TICK);
  return id;
}

export function dismissToast(id: string): void {
  if (toastManager().dismiss(id)) showToasts();
}

export function ToastHost(props: { bottom?: number }) {
  const color = (tone: ToastTone): string => ({ info: UI.accent, success: UI.success, warning: UI.warning, danger: UI.danger })[tone];
  return (
    <View style={{ position: "absolute", right: SPACE.xl, bottom: props.bottom ?? SPACE.xl, width: TOAST_WIDTH, zIndex: 100, pointerEvents: "box-none" }}>
      <ToastStack
        placement="bottomRight"
        style={{ width: TOAST_WIDTH }}
        onExpandedChange={(e) => (paused = e.expanded)}
        onCancel={() => {
          const newest = toasts().at(-1);
          if (newest !== undefined) dismissToast(newest.id);
        }}
      >
        <Each of={toasts()} key={(item) => item.id}>
          {(item) => {
            const tone = () => item().message.tone ?? "info";
            return (
              <Toast
                testID={item().id}
                transitionStatus={item().status}
                role={tone() === "danger" ? "alert" : "status"}
                accessibilityLabel={[item().message.title, item().message.message].filter(Boolean).join(". ")}
                onDismissRequest={() => dismissToast(item().id)}
                class={reduceMotion() ? undefined : "transition-opacity duration-150"}
                startingClass={reduceMotion() ? undefined : "opacity-0"}
                endingClass={reduceMotion() ? undefined : "opacity-0"}
                style={{ ...popupSurface(), width: TOAST_WIDTH, flexDirection: "row", alignItems: "flex-start", gap: SPACE.md, padding: SPACE.lg, paddingRight: SPACE.md }}
              >
                <View style={{ height: TYPE.strong.lineHeight, justifyContent: "center" }}>
                  <Icon name={() => TOAST_ICON[tone()]} size={14} color={() => color(tone())} />
                </View>
                <View style={{ flexGrow: 1, flexShrink: 1, flexBasis: 0, gap: 2 }}>
                  <Text style={{ ...TYPE.strong, color: UI.text }}>{item().message.title}</Text>
                  {item().message.message === undefined ? null : <Text style={{ ...TYPE.small, color: UI.textSecondary }}>{item().message.message}</Text>}
                </View>
                {item().message.action === undefined ? null : (
                  <Button
                    label={item().message.action?.label ?? ""}
                    size="sm"
                    onPress={() => {
                      item().message.action?.run();
                      dismissToast(item().id);
                    }}
                  />
                )}
                <IconButton icon="close" label="Dismiss" size="sm" onPress={() => dismissToast(item().id)} />
              </Toast>
            );
          }}
        </Each>
      </ToastStack>
    </View>
  );
}
