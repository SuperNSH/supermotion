import { Text, View, signal, type JSX } from "nsh";

import { openSource } from "./native-studio-side-panels";
import type { StudioApp } from "./native-studio-app";
import { importMedia } from "./native-studio-app-commands";
import { fileName, wallTime } from "./native-studio-files";
import { Button, Icon, IconButton, SPACE, TYPE, UI, popupSurface, toast, type IconName } from "./native-studio-kit";
import { addFromLibrary, libraryItem } from "./native-studio-library";
import { messageOf } from "./native-studio-media";
import { setLayout, setPrefs, studioPrefs } from "./native-studio-prefs";
import { unlistedDocuments } from "./native-studio-state";
import type { StudioStore } from "./native-studio-store";

type NoticeProps = { id: string; icon: IconName; tone: "warning" | "danger" | "info"; text: string; children?: JSX.Element; onDismiss?: () => void };

function Notice(props: NoticeProps): JSX.Element {
  const ink = () => ({ warning: UI.warning, danger: UI.danger, info: UI.accent })[props.tone];
  return (
    <View
      testID={`notice-${props.id}`}
      role={props.tone === "danger" ? "alert" : "status"}
      accessibilityLabel={props.text}
      style={{ minHeight: 34, flexDirection: "row", alignItems: "center", gap: SPACE.md, paddingLeft: SPACE.lg, paddingRight: SPACE.sm, paddingVertical: SPACE.xs, backgroundColor: UI.overlay, borderBottomWidth: 1, borderBottomColor: UI.line }}
    >
      <Icon name={props.icon} size={14} color={ink} />
      <Text style={{ ...TYPE.body, color: UI.text, flexGrow: 1, flexShrink: 1, flexBasis: 0 }}>{props.text}</Text>
      {props.children}
      {props.onDismiss === undefined ? null : <IconButton size="sm" icon="close" label="Dismiss this notice" onPress={props.onDismiss} />}
    </View>
  );
}

async function replaceUnreadable(app: StudioApp): Promise<void> {
  try {
    const copy = await app.safety.replaceUnreadable();
    if (copy !== null) toast({ title: "The studio file was replaced", message: `The old one is ${copy}`, tone: "success" });
  } catch (error) {
    toast({ title: "The studio file was left as it is", message: `It could not be copied: ${messageOf(error)}`, tone: "danger" });
  }
}

export function notReplaced(error: unknown): void {
  toast({ title: "Your edits were left as they are", message: `They could not be kept as a version first: ${messageOf(error)}`, tone: "danger" });
}

function conflictText(store: StudioStore, problem: string | null): string {
  const file = fileName(store.sidecarPath() ?? "The studio file");
  return problem === null ? `${file} was changed by another program.` : `${file} was changed by another program and cannot be read: ${problem}. Saving keeps a copy of it.`;
}

export function Notices(props: { app: StudioApp }): JSX.Element {
  const { app } = props;
  const { safety, host, store } = app;
  const ffmpegSeen = signal(false);
  const unlistedSeen = signal<string | null>(null);
  return (
    <>
      {() => {
        const status = host?.status();
        if (status?.state === "unavailable") {
          return (
            <Notice id="host" icon="error" tone="danger" text={`The helper process stopped${status.message === null ? "" : `: ${status.message}`}. Editing and saving still work; media, exact pictures and checks wait for it.`}>
              <Button size="sm" label="Restart it" onPress={() => { host?.retry(); void app.media.refresh(); }} />
              <Button size="sm" tone="ghost" label="Check this computer" onPress={() => app.dialog.set("system")} />
            </Notice>
          );
        }
        return status?.state === "restarting" ? <Notice id="host-restarting" icon="loop" tone="info" text="The helper process stopped and is starting again." /> : null;
      }}
      {() =>
        host?.status().ffmpeg === false && !ffmpegSeen() ? (
          <Notice id="ffmpeg" icon="warning" tone="warning" text="ffmpeg was not found. Editing, stills, PNG sequences and the system encoder work; video in the preview, sound, GIF and WebM need it." onDismiss={() => ffmpegSeen.set(true)}>
            <Button size="sm" label="How to install" onPress={() => app.dialog.set("help")} />
          </Notice>
        ) : null
      }
      {() => {
        const found = safety.recovered();
        return found === null ? null : (
          <Notice id="recovered" icon="history" tone="warning" text={`Unsaved edits from ${wallTime(found.savedAt)} were found.`}>
            <Button size="sm" tone="primary" label="Restore them" onPress={() => void safety.restoreRecovered().catch(notReplaced)} />
            <Button size="sm" tone="ghost" label="Discard them" onPress={() => void safety.discardRecovered()} />
          </Notice>
        );
      }}
      {() => {
        const back = safety.restored();
        return back === null ? null : (
          <Notice id="restored" icon="history" tone="info" text={`Your unsaved edits from ${wallTime(back.savedAt)} are back.`} onDismiss={() => safety.restored.set(null)}>
            <Button size="sm" tone="ghost" label="Go back to the saved file" onPress={() => { safety.restored.set(null); app.dialog.set("revert"); }} />
          </Notice>
        );
      }}
      {() =>
        safety.conflict() === null ? null : (
          <Notice id="conflict" icon="warning" tone="warning" text={conflictText(store, safety.conflict()?.problem ?? null)}>
            {() => (safety.conflict()?.problem == null ? <Button size="sm" label="Compare" onPress={() => app.dialog.set("compare")} /> : null)}
            {() => (safety.conflict()?.problem == null ? <Button size="sm" label="Use the file" onPress={() => void safety.takeTheirs().catch(notReplaced)} /> : null)}
            <Button size="sm" label="Keep mine and save" onPress={() => void safety.keepMine().catch(notReplaced)} />
          </Notice>
        )
      }
      {() => {
        const unlisted = unlistedDocuments(store.ui().comps, store.ui().documents);
        const names = unlisted.join(", ");
        return unlisted.length === 0 || unlistedSeen() === names ? null : (
          <Notice id="unlisted" icon="info" tone="info" text={`The studio file also holds layers for ${names}, which the source does not have. They stay in the file.`} onDismiss={() => unlistedSeen.set(names)}>
            <Button size="sm" label="Copy them here…" onPress={() => app.dialog.set("copyOverlay")} />
          </Notice>
        );
      }}
      {() => {
        const error = safety.recoveryError();
        return error === null ? null : <Notice id="recovery-error" icon="warning" tone="warning" text={error} onDismiss={() => safety.recoveryError.set(null)} />;
      }}
      {() =>
        store.loadStatus() === "error" ? (
          <Notice id="load-error" icon="error" tone="danger" text={`${fileName(store.sidecarPath() ?? "The studio file")} could not be read, so it is left as it is: ${store.loadError() ?? "unknown error"}`}>
            <Button size="sm" label="Try again" onPress={() => void safety.reload()} />
            <Button size="sm" tone="ghost" label="Replace it, keep a copy" onPress={() => void replaceUnreadable(app)} />
            <Button size="sm" tone="ghost" label="Older versions" onPress={() => app.dialog.set("versions")} />
          </Notice>
        ) : null
      }
    </>
  );
}

export function SourceErrorCard(props: { app: StudioApp }): JSX.Element {
  const { app } = props;
  const hidden = signal<unknown>(null);
  return () => {
    const error = app.host?.sourceError() ?? null;
    if (error === null || hidden() === error) return null;
    const place = error.file === null ? null : `${error.file}${error.line === null ? "" : `:${error.line}${error.column === null ? "" : `:${error.column}`}`}`;
    return (
      <View testID="source-error" role="alert" accessibilityLabel={`Error in the source: ${error.message}`} style={{ ...popupSurface(), position: "absolute", left: SPACE.xl, right: SPACE.xl, bottom: SPACE.xl, maxHeight: 240, padding: SPACE.lg, gap: SPACE.md, borderColor: UI.danger, zIndex: 20 }}>
        <View style={{ flexDirection: "row", alignItems: "center", gap: SPACE.md }}>
          <Icon name="error" size={14} color={() => UI.danger} />
          <Text style={{ ...TYPE.strong, color: UI.text, flexGrow: 1 }}>The source has an error; the last good picture is shown</Text>
          <IconButton size="sm" icon="close" label="Hide the source error" onPress={() => hidden.set(error)} />
        </View>
        <View selectable><Text style={{ ...TYPE.small, fontFamily: "monospace", color: UI.textSecondary, numberOfLines: 8 }}>{error.message}</Text></View>
        {place === null ? null : (
          <View style={{ flexDirection: "row" }}>
            <Button size="sm" icon="file" label={`Open ${place}`} onPress={() => void openSource(app, error)} />
          </View>
        )}
      </View>
    );
  };
}

export function WelcomeCard(props: { app: StudioApp }): JSX.Element {
  const { app } = props;
  const { store } = app;
  const shown = () => studioPrefs().welcome && store.comp() !== null && store.layers().length === 0 && !store.canUndo() && store.loadStatus() !== "idle" && store.loadStatus() !== "error" && !store.playing();
  return () =>
    shown() ? (
      <View testID="welcome" style={{ position: "absolute", left: 0, right: 0, bottom: SPACE.xl, alignItems: "center", pointerEvents: "box-none", zIndex: 10 }}>
        <View style={{ ...popupSurface(), flexDirection: "row", alignItems: "center", gap: SPACE.md, padding: SPACE.md, paddingLeft: SPACE.lg }}>
          <Text style={{ ...TYPE.body, color: UI.textSecondary }}>Start with</Text>
          <Button label="A title" accessibilityLabel="Start with a title" icon="text" onPress={() => { const item = libraryItem("title"); if (item !== undefined) addFromLibrary(store, item); }} />
          <Button label="Media" accessibilityLabel="Start with media" icon="import" onPress={() => void importMedia(store)} disabled={app.host === null} />
          <Button label="Elements" accessibilityLabel="Start with elements" icon="layers" onPress={() => setLayout({ leftOpen: true, leftTab: "elements" })} />
          <Button label="Help" accessibilityLabel="Read the help" tone="ghost" onPress={() => app.dialog.set("help")} />
          <IconButton size="sm" icon="close" label="Do not show the start card" onPress={() => setPrefs({ welcome: false })} />
        </View>
      </View>
    ) : null;
}
