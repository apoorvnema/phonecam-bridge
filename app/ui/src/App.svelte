<script lang="ts">
  import { onMount, tick } from "svelte";
  import * as api from "./api";
  import type {
    CaptureFolder,
    DeviceInfo,
    FolderInfo,
    RecordingStatus,
    Status,
    StreamSettings,
    UpdateInfo,
    WirelessService,
  } from "./api";
  import { LABELS, canConnect } from "./api";

  let status = $state<Status>({ state: "not_connected", detail: "", device: null });
  let devices = $state<DeviceInfo[]>([]);
  let settings = $state<StreamSettings | null>(null);
  let busy = $state<string | null>(null); // what's running, e.g. "wifi:0123abcd"
  let notice = $state<{ text: string; error: boolean; reveal?: boolean } | null>(null);

  // "Add a phone over Wi-Fi" panel
  let showAdd = $state(false);
  let address = $state("");
  let scanned = $state<string[] | null>(null);
  let services = $state<WirelessService[]>([]);
  let pairCode = $state<Record<string, string>>({});
  let manualPairAddr = $state("");
  let manualPairCode = $state("");

  // Screen view (scrcpy) and its phone-buttons toolbar; the toolbar choice is kept per PC.
  let screenOk = $state(false);
  let screenButtons = $state(localStorage.getItem("pcb.screenButtons") !== "off");
  $effect(() => localStorage.setItem("pcb.screenButtons", screenButtons ? "on" : "off"));
  // How the screen view opens; the phone-buttons bar switches them while it is open.
  let screenOff = $state(localStorage.getItem("pcb.screenOff") === "on");
  $effect(() => localStorage.setItem("pcb.screenOff", screenOff ? "on" : "off"));
  let screenOnTop = $state(localStorage.getItem("pcb.screenOnTop") === "on");
  $effect(() => localStorage.setItem("pcb.screenOnTop", screenOnTop ? "on" : "off"));

  /** A setting changed: open screen views switch to it now. */
  async function applyViewOption(key: keyof api.ViewOptions, on: boolean) {
    for (const d of devices) {
      const open = await api.screenOptions(d.serial).catch(() => null);
      if (!open || open[key] === on) continue;
      try {
        await api.setScreenOptions(d.serial, { ...open, [key]: on });
      } catch (e) {
        say(String(e), true);
      }
    }
  }

  let paused = $state(false);

  // Camera photo and recording (photos to Pictures, videos to Videos).
  let recording = $state<RecordingStatus>({ recording: false, file: null, message: null });
  let recordingSince = $state<number | null>(null);
  let now = $state(Date.now());
  const elapsed = $derived.by(() => {
    if (recordingSince === null) return "";
    const s = Math.max(0, Math.floor((now - recordingSince) / 1000));
    return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
  });
  $effect(() => {
    if (!recording.recording) return;
    const t = setInterval(() => (now = Date.now()), 500);
    return () => clearInterval(t);
  });

  // Where photos/screenshots and recordings are saved.
  let folders = $state<FolderInfo | null>(null);
  const folderRows: { which: CaptureFolder; label: string }[] = [
    { which: "photos", label: "Photos and screenshots" },
    { which: "videos", label: "Recordings" },
  ];

  function followRecording(r: RecordingStatus) {
    if (r.recording && !recording.recording) recordingSince = Date.now();
    if (!r.recording) recordingSince = null;
    recording = r;
  }
  let autostart = $state(false);
  let version = $state("");
  let available = $state<UpdateInfo | null>(null);

  async function toggleAutostart(on: boolean) {
    try {
      await api.setAutostart(on);
      autostart = on;
    } catch (e) {
      say(String(e), true);
    }
  }

  // Camera preview: opens the "PhoneCam Bridge" camera like any other app would.
  let previewOn = $state(false);
  let previewError = $state("");
  let video = $state<HTMLVideoElement | null>(null);
  let stream: MediaStream | null = null;

  const findCamera = async () =>
    (await navigator.mediaDevices.enumerateDevices()).find(
      (d) => d.kind === "videoinput" && d.label.startsWith("PhoneCam Bridge"),
    );

  async function startPreview() {
    previewError = "";
    try {
      let cam = await findCamera();
      if (!cam) {
        // Camera names stay hidden until a camera has been opened once in this window.
        const s = await navigator.mediaDevices.getUserMedia({ video: true });
        s.getTracks().forEach((t) => t.stop());
        cam = await findCamera();
      }
      if (!cam) throw new Error("Windows doesn't list the “PhoneCam Bridge” camera.");
      stream = await navigator.mediaDevices.getUserMedia({
        video: {
          deviceId: { exact: cam.deviceId },
          width: { ideal: settings?.width ?? 1280 },
          height: { ideal: settings?.height ?? 720 },
        },
      });
      previewOn = true;
      await tick();
      if (video) video.srcObject = stream;
    } catch (e) {
      stopPreview();
      const name = e instanceof DOMException ? e.name : "";
      previewError =
        name === "NotReadableError"
          ? "Another app is using the camera right now. Windows lets one app use it at a time."
          : String(e);
    }
  }

  function stopPreview() {
    stream?.getTracks().forEach((t) => t.stop());
    stream = null;
    previewOn = false;
  }

  async function showScreen(d: DeviceInfo) {
    await run(`screen:${d.serial}`, () => api.showScreen(d.serial, d.model ?? "Android phone", screenButtons, { screen_off: screenOff, on_top: screenOnTop }));
  }

  const idle = $derived(canConnect(status.state));
  const quality = $derived(settings ? `${settings.width}x${settings.height}` : "1280x720");

  function say(text: string, error = false) {
    notice = { text, error };
  }

  const fileName = (path: string) => path.split(/[\\/]/).pop() ?? path;

  /** Runs an action, showing progress on `key` and any error as a notice. */
  async function run<T>(key: string, f: () => Promise<T>, done?: (v: T) => string | void) {
    busy = key;
    notice = null;
    try {
      const v = await f();
      const msg = done?.(v);
      if (msg) say(msg);
    } catch (e) {
      say(String(e), true);
    } finally {
      busy = null;
    }
  }

  function update(change: Partial<StreamSettings>) {
    if (!settings) return;
    const next = { ...settings, ...change };
    if (change.width) next.bitrate = change.width >= 1920 ? 10_000_000 : 6_000_000;
    settings = next;
    api.setSettings(next);
  }

  function setQuality(v: string) {
    const [width, height] = v.split("x").map(Number);
    update({ width, height });
  }

  function deviceHint(d: DeviceInfo): string | null {
    switch (d.state) {
      case "unauthorized":
        return "Accept the “Allow USB debugging?” prompt on the phone.";
      case "offline":
        return "The phone is offline. Reconnect the cable or check Wi-Fi.";
      case "away":
        return "Not reachable right now. It reconnects by itself when it's back on this network.";
      default:
        return null;
    }
  }

  async function refreshServices() {
    try {
      services = await api.wirelessServices();
    } catch (e) {
      services = [];
    }
  }

  onMount(() => {
    api.getStatus().then((s) => (status = s));
    api.getSettings().then((s) => (settings = s));
    api.listDevices().then((d) => (devices = d));
    api.screenAvailable().then((ok) => (screenOk = ok));
    api.getPaused().then((p) => (paused = p));
    api.getAutostart().then((on) => (autostart = on)).catch(() => {});
    api.appVersion().then((v) => (version = v));
    api.getUpdate().then((u) => (available = u));
    api.getRecording().then(followRecording);
    api.getCaptureFolders().then((f) => (folders = f));
    const off = [
      api.onRecording(followRecording),
      api.onCaptured((c) => {
        notice = { text: `Saved ${c.what}: ${fileName(c.file)}`, error: false, reveal: true };
      }),
      api.onNotice((text) => say(text, true)),
      // The buttons next to the screen view switch these too; keep the settings in step.
      api.onScreenOptions((_, o) => {
        screenOff = o.screen_off;
        screenOnTop = o.on_top;
      }),
      api.onPaused((p) => (paused = p)),
      api.onUpdate((u) => (available = u)),
      api.onWindowHidden(stopPreview),
      api.onStatus((s) => (status = s)),
      api.onDevices((d) => (devices = d)),
      api.onSettings((s) => (settings = s)),
    ];
    return () => {
      stopPreview();
      off.forEach((p) => p.then((f) => f()));
    };
  });

  $effect(() => {
    if (!showAdd) return;
    refreshServices();
    const t = setInterval(refreshServices, 3000);
    return () => clearInterval(t);
  });
</script>

<main>
  <section class="status {status.state}">
    <span class="dot"></span>
    <div>
      <strong>{LABELS[status.state]}</strong>
      {#if status.device}<span class="muted"> · {status.device}</span>{/if}
      {#if status.detail}<p>{status.detail}</p>{/if}
    </div>
    {#if !idle}
      <button onclick={api.disconnect}>Disconnect</button>
    {:else if status.state === "error" || status.state === "disconnected"}
      <button onclick={api.dismiss}>Dismiss</button>
    {/if}
  </section>

  {#if available}
    <section class="update">
      <span class="grow">Version {available.version} is available.</span>
      <button
        class="primary"
        disabled={busy !== null}
        title={available.can_install
          ? "Downloads and installs it, then restarts. The camera stops for a moment."
          : "Opens the download page"}
        onclick={() => run("update", api.installUpdate)}
      >
        {#if !available.can_install}Download{:else if busy === "update"}Installing…{:else}Install and restart{/if}
      </button>
    </section>
  {/if}

  {#if notice}
    <p class="notice" class:error={notice.error}>
      {notice.text}
      {#if notice.reveal}<button class="link" onclick={() => api.showLastCapture()}>Show in folder</button>{/if}
      <button class="link" onclick={() => (notice = null)}>✕</button>
    </p>
  {/if}

  {#if settings}
    <section class="card">
      <h2>Camera <span class="hint">changes apply right away</span></h2>
      <div class="row">
        <label>
          Lens
          <select value={settings.camera} onchange={(e) => update({ camera: e.currentTarget.value })}>
            <option value="back">Back</option>
            <option value="front">Front</option>
          </select>
        </label>
        <label>
          Quality
          <select value={quality} onchange={(e) => setQuality(e.currentTarget.value)}>
            <option value="1280x720">720p</option>
            <option value="1920x1080">1080p</option>
          </select>
        </label>
        <label>
          Rotation
          <select
            value={settings.rotation}
            onchange={(e) => update({ rotation: e.currentTarget.value as StreamSettings["rotation"] })}
          >
            <option value="auto">Auto</option>
            <option value="0">0°</option>
            <option value="90">90°</option>
            <option value="180">180°</option>
            <option value="270">270°</option>
          </select>
        </label>
      </div>
      <div class="preview-row">
        {#if previewOn}
          <button onclick={stopPreview}>Stop preview</button>
        {:else}
          <button onclick={startPreview} title="Shows what apps get from the “PhoneCam Bridge” camera">
            Preview camera
          </button>
        {/if}
        <button
          class:primary={paused}
          title={paused
            ? "Turns the phone camera back on"
            : "Turns the phone camera off; apps keep showing the last frame"}
          onclick={() => api.setPaused(!paused)}
        >{paused ? "Resume" : "Pause"}</button>
        {#if paused}
          <span class="warn small">Paused: apps see the last frame.</span>
        {:else if !idle && !previewOn}
          <span class="muted small">Turns the phone camera on while open.</span>
        {/if}
      </div>
      <div class="preview-row">
        <button
          disabled={status.state !== "connected" || busy === "photo"}
          title="Saves what the camera shows now as a PNG in your Pictures folder"
          onclick={() => run("photo", api.takePhoto)}
        >{busy === "photo" ? "Taking photo…" : "Take photo"}</button>
        <button
          class:recording={recording.recording}
          disabled={status.state !== "connected" && !recording.recording}
          title={recording.recording
            ? "Stops and saves the video"
            : "Records the camera as an .mp4 in your Videos folder (the phone camera stays on)"}
          onclick={() => run("record", () => api.setRecording(!recording.recording))}
        >{recording.recording ? "Stop recording" : "Record"}</button>
        {#if recording.recording}
          <span class="rec small"><span class="rec-dot"></span>Recording {elapsed}</span>
        {:else if status.state !== "connected"}
          <span class="muted small">Connect a phone to take photos or record.</span>
        {/if}
      </div>
      {#if previewError}<p class="warn small">{previewError}</p>{/if}
      {#if previewOn}
        <!-- svelte-ignore a11y_media_has_caption -->
        <video class="preview" bind:this={video} autoplay muted playsinline></video>
      {/if}
    </section>
  {/if}

  <section class="card">
    <h2>Phones</h2>
    {#if devices.length === 0}
      <p class="muted">
        No phone found. Plug it in with USB debugging on (Settings → Developer options), or add
        one over Wi-Fi below.
      </p>
    {/if}
    <ul>
      {#each devices as d (d.serial)}
        <li>
          <div class="grow">
            <strong>{d.model ?? "Android phone"}</strong>
            <span class="tag">{d.transport === "usb" ? "USB" : "Wi-Fi"}</span>
            {#if d.transport === "wifi"}<span class="muted small">{d.serial}</span>{/if}
            {#if deviceHint(d)}<p class="warn small">{deviceHint(d)}</p>{/if}
            <div class="actions">
              {#if d.state === "ready" && screenOk}
                <button
                  class="link"
                  disabled={busy !== null}
                  title="Shows the phone's screen in a window; you can use it with mouse and keyboard"
                  onclick={() => showScreen(d)}
                >{busy === `screen:${d.serial}` ? "Opening screen…" : "Show screen"}</button>
              {/if}
              {#if d.state === "ready"}
                <button
                  class="link"
                  disabled={busy !== null}
                  title="Browse the phone's files: copy them to the PC, copy files to the phone, move, rename, delete"
                  onclick={() => run(`files:${d.serial}`, () => api.openFiles(d.serial, d.model ?? "Android phone"))}
                >Files</button>
              {/if}
              {#if d.state === "ready" && !d.serial.endsWith(":5555")}
                <button
                  class="link"
                  disabled={busy !== null}
                  title="Switches adb on this phone to a fixed Wi-Fi address (port 5555) until it restarts. Works on any Android version; unplug afterwards."
                  onclick={() =>
                    run(`wifi:${d.serial}`, () => api.enableWifi(d.serial), (addr) =>
                      `Fixed IP mode is on (${addr}). You can unplug the cable.`)}
                >
                  {busy === `wifi:${d.serial}` ? "Switching to fixed IP…" : "Use fixed IP (Wi-Fi)"}
                </button>
              {/if}
              {#if d.serial.endsWith(":5555") && d.state === "ready" && d.remembered}
                <button
                  class="link"
                  disabled={busy !== null}
                  onclick={() => run(`off:${d.serial}`, () => api.disableWifi(d.serial), () => "Fixed IP mode is off.")}
                >Turn off fixed IP</button>
              {/if}
              {#if d.transport === "wifi" && !d.remembered && d.state === "ready"}
                <button class="link" onclick={() => api.remember(d.serial)}
                  title="Reconnect to this phone automatically">Remember</button>
              {/if}
              {#if d.transport === "wifi"}
                <button
                  class="link"
                  disabled={busy !== null}
                  onclick={() => run(`forget:${d.serial}`, () => api.forget(d.serial), () => `Removed ${d.serial}.`)}
                >{d.remembered ? "Forget" : "Remove"}</button>
              {/if}
            </div>
          </div>
          {#if status.device === d.serial && !idle}
            <span class="muted">{LABELS[status.state]}</span>
          {:else}
            <button
              class="primary"
              disabled={!idle || d.state !== "ready"}
              onclick={() => api.connect(d.serial)}>Connect</button
            >
          {/if}
        </li>
      {/each}
    </ul>
    {#if screenOk}
      <label class="check small">
        <input type="checkbox" bind:checked={screenButtons} />
        Show phone buttons (Back, Home, Recents, Power, Volume) next to the screen view
      </label>
      <label class="check small" title="The phone stays awake and is still controlled from the PC; its screen comes back when the view closes, or press its Power button">
        <input type="checkbox" bind:checked={screenOff} onchange={() => applyViewOption("screen_off", screenOff)} />
        Turn the phone's own screen off while it's shown on the PC
      </label>
      <label class="check small">
        <input type="checkbox" bind:checked={screenOnTop} onchange={() => applyViewOption("on_top", screenOnTop)} />
        Keep the screen view on top of other windows
      </label>
      <p class="muted small">They also switch an open screen view (as do 📴 and 📌 next to it); turning the phone's screen off or on reopens the view in place.</p>
    {/if}
  </section>

  <section class="card">
    <button class="link heading" onclick={() => (showAdd = !showAdd)}>
      {showAdd ? "▾" : "▸"} Add a phone over Wi-Fi
    </button>
    {#if showAdd}
      <div class="add">
        <h3>Connect by IP address <span class="muted small">(any Android)</span></h3>
        <div class="row">
          <input class="grow" placeholder="192.168.1.23 or 192.168.1.23:41234" bind:value={address} />
          <button
            disabled={busy !== null || !address.trim()}
            onclick={() => run("addr", () => api.addAddress(address), (a) => { address = ""; return `Connected to ${a}.`; })}
            >Connect</button
          >
        </div>
        <p class="muted small">
          <b>Easiest, any version:</b> plug the phone in once and click <b>Use fixed IP (Wi-Fi)</b>
          next to it; then it's reachable at its IP (port 5555) until it restarts.
          <b>Android 11+ without a cable:</b> pair below once, then enter the IP address &amp; port
          shown under Wireless debugging.
        </p>
        <button
          disabled={busy !== null}
          title="Looks for phones in fixed IP mode on this PC's network (port 5555)"
          onclick={() =>
            run("scan", () => api.scanNetwork(), (found) => {
              scanned = found;
              return found.length
                ? `Found ${found.length} phone(s). Nothing was sent to them; pick one to connect.`
                : "No new phones in fixed IP mode found on this network.";
            })}
        >
          {busy === "scan" ? "Scanning…" : "Scan this network"}
        </button>
        {#if scanned?.length}
          <p class="muted small">
            Found these. Connecting asks the phone to allow this PC (only the first time).
          </p>
          {#each scanned as addr (addr)}
            <div class="row service">
              <span class="grow">{addr}</span>
              <button
                disabled={busy !== null}
                onclick={() =>
                  run(`addr:${addr}`, () => api.addAddress(addr), (a) => {
                    scanned = scanned?.filter((x) => x !== addr) ?? null;
                    return `Connected to ${a}. If the phone asks, tap Allow.`;
                  })}>Connect</button
              >
            </div>
          {/each}
        {/if}

        <h3>Pair with Wireless debugging <span class="muted small">(Android 11+)</span></h3>
        <p class="muted small">
          On the phone: Developer options → <b>Wireless debugging</b> → <b>Pair device with pairing
          code</b>. Type the IP address &amp; port and the code it shows:
        </p>
        <div class="row">
          <input class="grow" placeholder="IP:port, e.g. 192.168.1.23:37891" bind:value={manualPairAddr} />
          <input class="code" placeholder="Code" maxlength="6" bind:value={manualPairCode} />
          <button
            disabled={busy !== null || !manualPairAddr.trim() || manualPairCode.trim().length !== 6}
            onclick={() =>
              run("pair-manual", () => api.pair(manualPairAddr.trim(), manualPairCode.trim()), () => {
                manualPairCode = "";
                return "Paired. Now connect with the IP address & port shown on the Wireless debugging screen.";
              })}>Pair</button
          >
        </div>
        {#each services as s (s.name + s.addr)}
          <div class="row service">
            <span class="grow">{s.name} <span class="muted small">{s.addr}</span></span>
            {#if s.kind === "pairing"}
              <input class="code" placeholder="Code" maxlength="6" bind:value={pairCode[s.addr]} />
              <button
                disabled={busy !== null || (pairCode[s.addr] ?? "").length !== 6}
                onclick={() => run(`pair:${s.addr}`, () => api.pair(s.addr, pairCode[s.addr]), () => "Paired.")}
                >Pair</button
              >
            {:else}
              <span class="muted small">paired</span>
            {/if}
          </div>
        {/each}
        <p class="muted small">
          Phones on the pairing screen show up above by themselves when this network allows
          discovery (mDNS). If not, type the IP address &amp; port and code yourself.
        </p>
      </div>
    {/if}
  </section>

  {#if folders}
    <section class="card">
      <h2>Saving <span class="hint">photos, screenshots and recordings</span></h2>
      {#each folderRows as row (row.which)}
        {@const custom = row.which === "photos" ? folders.photos_custom : folders.videos_custom}
        <div class="folder">
          <div class="grow">
            <span class="small">{row.label}</span>
            <p class="muted small path" title={folders[row.which]}>
              {folders[row.which]}{#if !custom} <span class="tag">default</span>{/if}
            </p>
          </div>
          <button
            disabled={busy !== null}
            onclick={() => run(`folder:${row.which}`, () => api.chooseCaptureFolder(row.which), (f) => {
              folders = f;
            })}>{busy === `folder:${row.which}` ? "Choosing…" : "Change…"}</button
          >
          <button class="link" onclick={() => run("open", () => api.openCaptureFolder(row.which))}>Open</button>
          {#if custom}
            <button
              class="link"
              title="Back to the Windows folder"
              onclick={() => run("reset", () => api.resetCaptureFolder(row.which), (f) => {
                folders = f;
              })}>Reset</button
            >
          {/if}
        </div>
      {/each}
    </section>
  {/if}

  <section class="card">
    <h2>App {#if version}<span class="hint">v{version}</span>{/if}</h2>
    <label class="check small">
      <input
        type="checkbox"
        checked={autostart}
        onchange={(e) => toggleAutostart(e.currentTarget.checked)}
      />
      Start with Windows (in the tray, and connect the phone if exactly one is ready)
    </label>
    {#if !available}
      <button
        class="link check-update"
        disabled={busy !== null}
        onclick={() =>
          run("check", api.checkUpdate, (u) => (u ? undefined : "PhoneCam Bridge is up to date."))}
      >{busy === "check" ? "Checking…" : "Check for updates"}</button>
    {/if}
  </section>

  <p class="muted footer">
    The phone camera is on only while an app uses “PhoneCam Bridge”. Closing this window keeps
    the bridge running; quit from the tray icon.
  </p>
</main>

<style>
  main { padding: 16px; display: flex; flex-direction: column; gap: 12px; }
  h2 { font-size: 13px; text-transform: uppercase; letter-spacing: 0.04em; color: var(--muted); margin: 0 0 8px; }
  h2 .hint { text-transform: none; letter-spacing: 0; font-weight: normal; margin-left: 6px; }
  h3 { font-size: 13px; margin: 12px 0 2px; }
  p { margin: 4px 0 0; }
  .muted { color: var(--muted); }
  .small { font-size: 12px; }
  .warn { color: #d97706; }
  .grow { flex: 1; min-width: 0; }
  .card, .status {
    background: var(--card);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 12px 14px;
  }
  .status { display: flex; align-items: center; gap: 12px; }
  .status > div { flex: 1; }
  .dot { width: 14px; height: 14px; border-radius: 50%; flex: none; background: #8a8f98; }
  .pairing .dot { background: #3b82f6; }
  .connecting .dot, .reconnecting .dot { background: #eab308; animation: pulse 1.2s infinite; }
  .connected .dot { background: #22c55e; }
  .disconnected .dot { background: #f97316; }
  .error .dot { background: #ef4444; }
  @keyframes pulse { 50% { opacity: 0.35; } }
  .notice { margin: 0; padding: 8px 12px; border-radius: 8px; background: #dcfce7; color: #14532d; }
  .notice.error { background: #fee2e2; color: #7f1d1d; }
  .row { display: flex; gap: 12px; align-items: center; }
  label { display: flex; flex-direction: column; gap: 4px; color: var(--muted); font-size: 12px; }
  ul { list-style: none; margin: 0; padding: 0; }
  li { display: flex; align-items: center; justify-content: space-between; gap: 8px; padding: 8px 0; border-top: 1px solid var(--border); }
  li:first-child { border-top: none; }
  .tag { font-size: 11px; border: 1px solid var(--border); border-radius: 4px; padding: 0 5px; margin: 0 6px; color: var(--muted); }
  .actions { display: flex; gap: 12px; margin-top: 2px; flex-wrap: wrap; }
  label.check {
    flex-direction: row; align-items: flex-start; gap: 8px; margin-top: 10px;
    font-size: 12px; line-height: 1.4; cursor: pointer;
  }
  label.check input {
    flex: none; width: 14px; height: 14px; margin: 2px 0 0; padding: 0;
    accent-color: var(--accent, #4f8cff); cursor: pointer;
  }
  .preview-row { display: flex; gap: 10px; align-items: center; margin-top: 10px; }
  button.recording { background: #ef4444; border-color: #ef4444; color: #fff; }
  .rec { display: inline-flex; align-items: center; gap: 6px; color: #ef4444; font-variant-numeric: tabular-nums; }
  .rec-dot { width: 8px; height: 8px; border-radius: 50%; background: #ef4444; animation: pulse 1.2s infinite; }
  .notice .link { margin-left: 8px; }
  .folder { display: flex; align-items: center; gap: 10px; padding: 6px 0; border-top: 1px solid var(--border); }
  .folder:first-of-type { border-top: none; }
  .path { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .preview { width: 100%; margin-top: 8px; border-radius: 8px; background: #000; aspect-ratio: 16 / 9; }
  button.link { border: none; background: none; padding: 0; color: var(--accent); font-size: 12px; }
  button.link.heading { font-size: 13px; font-weight: 600; color: var(--text); }
  .add { display: flex; flex-direction: column; gap: 6px; align-items: flex-start; }
  .add .row { width: 100%; }
  .service { padding: 4px 0; }
  input {
    font: inherit;
    padding: 5px 8px;
    border-radius: 6px;
    border: 1px solid var(--border);
    background: var(--card);
    color: var(--text);
  }
  input.code { width: 72px; }
  .footer { font-size: 12px; text-align: center; }
  .update {
    display: flex; align-items: center; gap: 10px; padding: 8px 12px; border-radius: 8px;
    background: var(--card); border: 1px solid var(--accent, #4f8cff);
  }
  button.check-update { margin-top: 8px; }
</style>
