import { Image, List, Text, View, computed, signal, untracked, type JSX } from "nsh";
import { Button as Pressable } from "nsh/base";
import { Menu, type MenuItem } from "nsh/desktop";

import { appOf, projectRoot, reveal, type StudioApp } from "./native-studio-app";
import { importMedia } from "./native-studio-app-commands";
import { fileName } from "./native-studio-files";
import type { HostMediaFile, HostMediaKind } from "./native-studio-host";
import { Button, EmptyState, FIGURES, Icon, IconButton, Modal, Progress, RADIUS, SPACE, ScrollArea, SearchField, Select, TRACKS, TRACK_TONE_OF, TYPE, UI, focusRing, toast, type IconName } from "./native-studio-kit";
import { LAYER_KIND_OF, type MediaDrag } from "./native-studio-media-add";
import { SCRUB_FRAMES, bytesText, messageOf, relinkCandidates, reportImport, secondsText, type MediaFilter, type MediaSort, type MissingMedia } from "./native-studio-media";
import { setLayout, studioLayout } from "./native-studio-prefs";
import type { StudioStore } from "./native-studio-store";

const ICON_OF: Record<HostMediaKind, IconName> = { image: "image", video: "video", audio: "audio", captions: "captions", font: "text" };
const FILTERS: readonly { value: MediaFilter; label: string; icon?: IconName }[] = [
  { value: "all", label: "All files" },
  { value: "video", label: "Video", icon: "video" },
  { value: "image", label: "Pictures", icon: "image" },
  { value: "audio", label: "Sound", icon: "audio" },
  { value: "captions", label: "Captions", icon: "captions" },
  { value: "font", label: "Fonts", icon: "text" },
  { value: "used", label: "In use" },
  { value: "unused", label: "Not used" },
];
const SORTS: readonly { value: MediaSort; label: string }[] = [
  { value: "name", label: "Name" },
  { value: "newest", label: "Newest" },
  { value: "largest", label: "Largest" },
  { value: "kind", label: "Kind" },
];
const THUMB_HEIGHT = 68;
const TILE_HEIGHT = THUMB_HEIGHT + 34;
const LINE_HEIGHT = 40;
const TILE_LEAST = 104;

const toneOf = (kind: HostMediaKind) => TRACKS[TRACK_TONE_OF[kind === "font" ? "text" : kind]];
const dragOf = (file: HostMediaFile): MediaDrag | undefined => (LAYER_KIND_OF[file.kind] === undefined ? undefined : { kind: "media", path: file.path, mediaKind: file.kind });

export function addToTimeline(app: StudioApp, file: HostMediaFile): void {
  if (LAYER_KIND_OF[file.kind] === undefined) return;
  app.media.add(file).catch((error: unknown) => toast({ title: `${fileName(file.path)} was not added`, message: messageOf(error), tone: "danger" }));
}

function mediaMenu(app: StudioApp, file: HostMediaFile): MenuItem[] {
  const { media } = app;
  const placed = LAYER_KIND_OF[file.kind] !== undefined;
  const targets = media.replaceTargets(file.kind);
  const used = app.store.layers().filter((layer) => layer.src === file.path);
  return [
    { label: "Add at the playhead", disabled: !placed, onSelect: () => addToTimeline(app, file) },
    { label: "Replace the selected layer", disabled: targets.length === 0, onSelect: () => media.replace(file.path, targets.map((layer) => layer.id)) },
    { label: "Select the layers that use it", disabled: used.length === 0, onSelect: () => app.store.dispatch({ type: "SELECT_LAYERS", ids: used.map((layer) => layer.id) }) },
    { type: "separator" },
    { label: "Show in the file manager", onSelect: () => void reveal(`${projectRoot(app)}/${file.path}`) },
  ];
}

type Scrub = { path: string; share: number };

function Picture(props: { app: StudioApp; file: HostMediaFile; scrub: Scrub | null; width: number; height: number }): JSX.Element {
  const { media } = props.app;
  const strip = () => (props.scrub?.path === props.file.path && props.file.kind === "video" ? media.filmstrip(props.file.path)() : null);
  const pictured = () => props.file.kind === "image" || props.file.kind === "video";
  const url = () => (pictured() ? media.thumbnail(props.file.path)() : null);
  const broken = signal<string | null>(null);
  const tile = () => Math.min(SCRUB_FRAMES - 1, Math.floor((props.scrub?.share ?? 0) * SCRUB_FRAMES));
  return (
    <View style={{ width: props.width, height: props.height, borderRadius: RADIUS.control, overflow: "hidden", alignItems: "center", justifyContent: "center", backgroundColor: pictured() ? UI.sunken : toneOf(props.file.kind).fill }}>
      {() => {
        const film = strip();
        if (film !== null) {
          const scale = props.height / film.height;
          const at = tile();
          const rows = Math.ceil(SCRUB_FRAMES / film.columns);
          return (
            <View style={{ width: film.width * scale, height: props.height, overflow: "hidden" }}>
              <Image src={film.url} style={{ position: "absolute", left: -(at % film.columns) * film.width * scale, top: -Math.floor(at / film.columns) * props.height, width: film.columns * film.width * scale, height: rows * props.height }} />
            </View>
          );
        }
        const picture = url();
        return (
          <>
            {() => (picture === null || broken() === picture ? <Icon name={ICON_OF[props.file.kind]} size={20} color={() => (pictured() ? UI.textTertiary : toneOf(props.file.kind).text)} /> : null)}
            {picture === null ? null : <Image src={picture} onError={() => broken.set(picture)} style={{ position: "absolute", left: 0, top: 0, width: "100%", height: "100%", objectFit: "contain" }} />}
          </>
        );
      }}
      {() =>
        props.scrub?.path === props.file.path && strip() !== null ? <View style={{ position: "absolute", top: 0, bottom: 0, width: 1, left: `${(props.scrub?.share ?? 0) * 100}%`, backgroundColor: UI.playhead }} /> : null
      }
    </View>
  );
}

function MediaCell(props: { app: StudioApp; file: () => HostMediaFile; grid: boolean; width: number; scrub: () => Scrub | null; onScrub: (scrub: Scrub | null) => void }): JSX.Element {
  const { app } = props;
  const { media } = app;
  const file = props.file;
  const uses = () => media.used().get(file().path) ?? 0;
  const timed = () => file().kind === "video" || file().kind === "audio";
  const length = () => (timed() ? media.info(file().path)()?.seconds : undefined);
  const details = () => {
    const info = file().kind === "image" || file().kind === "video" ? media.info(file().path)() : null;
    const size = info?.width === undefined || info.height === undefined ? null : `${info.width} × ${info.height}`;
    return [length() === undefined ? null : secondsText(length() ?? 0), size, bytesText(file().bytes)].filter((part) => part !== null).join(" · ");
  };
  const spoken = () => `${fileName(file().path)}, ${details()}${uses() > 0 ? `, used ${uses()} times` : ""}`;
  const thumbWidth = () => (props.grid ? props.width - SPACE.xs * 2 : 48);
  const badge = (text: () => string, side: "left" | "right") => (
    <View style={{ position: "absolute", bottom: 4, [side]: 4, height: 15, paddingHorizontal: 4, borderRadius: RADIUS.sm, backgroundColor: "#000000a6", justifyContent: "center" }}>
      <Text style={{ ...TYPE.micro, ...FIGURES, color: "#ffffff" }}>{text()}</Text>
    </View>
  );
  return (
    <View
      role="button"
      testID={`media-${file().path}`}
      accessibilityLabel={spoken()}
      dragValue={dragOf(file())}
      dragPreview={
        <View style={{ opacity: 0.9 }}>
          <Picture app={app} file={file()} scrub={null} width={96} height={54} />
        </View>
      }
      onPress={(e) => {
        if (e.clickCount !== 1) addToTimeline(app, file());
      }}
      onContextMenu={(e) => void Menu.popup(untracked(() => mediaMenu(app, file())), e.pagePosition)}
      onMouseMove={(e) => {
        if (file().kind === "video") props.onScrub({ path: file().path, share: Math.min(1, Math.max(0, (e.position.x - SPACE.xs) / thumbWidth())) });
      }}
      onMouseLeave={() => props.onScrub(null)}
      style={{
        width: props.width,
        height: props.grid ? TILE_HEIGHT : LINE_HEIGHT,
        padding: SPACE.xs,
        gap: props.grid ? SPACE.xs : SPACE.md,
        flexDirection: props.grid ? "column" : "row",
        alignItems: props.grid ? "stretch" : "center",
        borderRadius: RADIUS.control,
      }}
      hoverStyle={{ backgroundColor: UI.raised }}
      focusVisibleStyle={focusRing(-2)}
    >
      <View>
        <Picture app={app} file={file()} scrub={props.scrub()} width={thumbWidth()} height={props.grid ? THUMB_HEIGHT : LINE_HEIGHT - SPACE.xs * 2} />
        {() => (props.grid && length() !== undefined ? badge(() => secondsText(length() ?? 0), "right") : null)}
        {() => (props.grid && uses() > 0 ? badge(() => `×${uses()}`, "left") : null)}
      </View>
      <View style={{ flexGrow: 1, flexShrink: 1, minWidth: 0 }}>
        <Text style={{ ...TYPE.small, color: UI.text, numberOfLines: 1 }}>{fileName(file().path)}</Text>
        {props.grid ? null : <Text style={{ ...TYPE.micro, ...FIGURES, color: UI.textTertiary, numberOfLines: 1 }}>{details()}</Text>}
      </View>
      {() => (props.grid || uses() === 0 ? null : <Text style={{ ...TYPE.micro, ...FIGURES, color: UI.textTertiary }}>{`×${uses()}`}</Text>)}
      {() => (props.grid ? null : <IconButton icon="plus" size="sm" label={`Add ${fileName(file().path)}`} disabled={LAYER_KIND_OF[file().kind] === undefined} onPress={() => addToTimeline(app, file())} />)}
    </View>
  );
}

function MissingRow(props: { app: StudioApp }): JSX.Element {
  const { media, relinking } = props.app;
  return () => {
    const [first] = media.missing();
    if (first === undefined) return null;
    const count = media.missing().length;
    return (
      <View testID="media-missing" style={{ flexDirection: "row", alignItems: "center", gap: SPACE.md, marginHorizontal: SPACE.md, marginBottom: SPACE.md, padding: SPACE.md, borderRadius: RADIUS.control, backgroundColor: UI.warningSoft }}>
        <Icon name="warning" size={14} color={() => UI.warning} />
        <Text style={{ ...TYPE.small, color: UI.text, flexGrow: 1, flexShrink: 1, flexBasis: 0 }}>{count === 1 ? `${fileName(first.path)} is missing` : `${count} files are missing`}</Text>
        <Button size="sm" label="Relink" onPress={() => relinking.set(first)} />
      </View>
    );
  };
}

export function MediaPanel(props: { store: StudioStore }): JSX.Element {
  const app = appOf(props.store);
  const { media } = app;
  const dropping = signal(false);
  const scrub = signal<Scrub | null>(null);
  const grid = () => studioLayout().mediaView === "grid";
  const inner = () => studioLayout().leftSize - SPACE.md * 2;
  const columns = computed(() => (grid() ? Math.max(1, Math.floor(inner() / TILE_LEAST)) : 1));
  const cellWidth = computed(() => Math.floor(inner() / columns()));
  const none = computed(() => media.shown().length === 0);
  const empty = (): JSX.Element => {
    if (app.host === null) return <EmptyState icon="folder" title="No project is open" message="Media is listed when the studio is opened with supermotion preview." />;
    if (media.status() === "failed") return <EmptyState icon="error" title="The project's files could not be listed" message={media.error() ?? undefined} action={<Button label="Try again" onPress={() => void media.refresh()} />} />;
    if (media.status() === "loading") return <EmptyState icon="folder" title="Reading the project's files" />;
    if (media.files().length > 0) return <EmptyState icon="search" title="No file matches" action={<Button label="Show all files" onPress={() => { media.query.set(""); media.filter.set("all"); }} />} />;
    return <EmptyState icon="import" title="No media yet" message="Import pictures, video and sound, or drop files here. They are copied into the project's assets folder." action={<Button label="Import media" icon="import" tone="primary" onPress={() => void importMedia(app.store)} />} />;
  };
  return (
    <View
      testID="media-bin"
      onFileDragEnter={() => dropping.set(true)}
      onFileDragLeave={() => dropping.set(false)}
      onFileDrop={(e) => {
        dropping.set(false);
        void media.importUris(e.uris).then(reportImport);
      }}
      style={{ flexGrow: 1, flexShrink: 1, minHeight: 0 }}
    >
      <View style={{ flexDirection: "row", alignItems: "center", gap: SPACE.xs, padding: SPACE.md, paddingBottom: SPACE.xs }}>
        <SearchField testID="media-search" label="Search media" placeholder="Search" value={media.query} onChange={(query) => media.query.set(query)} />
        <IconButton icon="import" label="Import media" onPress={() => void importMedia(app.store)} disabled={app.host === null} />
        <IconButton icon={() => (grid() ? "list" : "grid")} label={() => (grid() ? "Show as a list" : "Show as a grid")} onPress={() => setLayout({ mediaView: grid() ? "list" : "grid" })} />
      </View>
      <View style={{ flexDirection: "row", alignItems: "center", gap: SPACE.xs, paddingHorizontal: SPACE.md, paddingBottom: SPACE.md }}>
        <Select label="Kind of media" options={FILTERS} value={media.filter} onChange={(filter) => media.filter.set(filter)} />
        <Select label="Sort media by" options={SORTS} value={media.sort} onChange={(sort) => media.sort.set(sort)} />
      </View>
      <MissingRow app={app} />
      {() => {
        const now = media.importing();
        if (now === null) return null;
        return (
          <View testID="media-importing" style={{ paddingHorizontal: SPACE.lg, paddingBottom: SPACE.md, gap: SPACE.xs }}>
            <Text style={{ ...TYPE.small, color: UI.textSecondary, numberOfLines: 1 }}>{`Importing ${now.name}`}</Text>
            <Progress label="Import" value={now.total === 0 ? null : now.done / now.total} />
          </View>
        );
      }}
      {() =>
        none() ? (
          empty()
        ) : (
          <List
            testID="media-list"
            each={media.shown()}
            keyExtractor={(file) => file.path}
            numColumns={columns()}
            estimatedItemSize={grid() ? TILE_HEIGHT : LINE_HEIGHT}
            contentStyle={{ paddingHorizontal: SPACE.md, paddingBottom: SPACE.md }}
            style={{ flexGrow: 1, flexShrink: 1, minHeight: 0 }}
          >
            {(file) => <MediaCell app={app} file={file} grid={grid()} width={cellWidth()} scrub={scrub} onScrub={(at) => scrub.set(at)} />}
          </List>
        )
      }
      {() =>
        dropping() ? (
          <View style={{ position: "absolute", left: SPACE.xs, top: SPACE.xs, right: SPACE.xs, bottom: SPACE.xs, borderRadius: RADIUS.panel, borderWidth: 2, borderColor: UI.accent, backgroundColor: UI.accentSoft, alignItems: "center", justifyContent: "center", pointerEvents: "none" }}>
            <Text style={{ ...TYPE.strong, color: UI.text }}>Copy into the project</Text>
          </View>
        ) : null
      }
    </View>
  );
}

export function RelinkDialog(props: { app: StudioApp }): JSX.Element {
  const { media, relinking } = props.app;
  const close = (): void => relinking.set(null);
  const choose = (missing: MissingMedia, path: string): void => {
    media.relink(missing, path);
    relinking.set(untracked(media.missing)[0] ?? null);
  };
  const found = () => {
    const missing = relinking();
    return missing === null ? [] : relinkCandidates(missing, media.files());
  };
  return (
    <Modal testID="relink-dialog" open={() => relinking() !== null} title="Find a missing file" onClose={close} footer={<Button label="Later" onPress={close} />}>
      <View style={{ gap: SPACE.lg }}>
        <Text style={{ ...TYPE.body, color: UI.textSecondary }}>
          {`${relinking()?.path ?? ""} is not in the project. ${relinking()?.layers.length ?? 0} layer(s) in ${relinking()?.comp ?? ""} use it. Choose the file to use instead; undo brings the old path back.`}
        </Text>
        <ScrollArea style={{ height: 260 }}>
          {() =>
            found().length === 0 ? (
              <EmptyState icon="file" title="No file of this kind in the project" message="Import the file first." action={<Button label="Import media" icon="import" onPress={() => void importMedia(props.app.store)} />} />
            ) : (
              found().map((file) => (
                <Pressable
                  accessibilityLabel={`Use ${file.path}`}
                  onPress={() => {
                    const missing = untracked(relinking);
                    if (missing !== null) choose(missing, file.path);
                  }}
                  style={{ height: 30, flexDirection: "row", alignItems: "center", gap: SPACE.md, paddingHorizontal: SPACE.md, borderRadius: RADIUS.control }}
                  hoverStyle={{ backgroundColor: UI.hover }}
                  focusVisibleStyle={focusRing(-2)}
                >
                  <Icon name={ICON_OF[file.kind]} size={14} />
                  <Text style={{ ...TYPE.body, color: UI.text, flexGrow: 1, flexShrink: 1, numberOfLines: 1 }}>{file.path}</Text>
                  <Text style={{ ...TYPE.small, ...FIGURES, color: UI.textTertiary }}>{bytesText(file.bytes)}</Text>
                </Pressable>
              ))
            )
          }
        </ScrollArea>
      </View>
    </Modal>
  );
}
