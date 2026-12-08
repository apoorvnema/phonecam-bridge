<script lang="ts">
  import { onMount } from "svelte";
  import {
    LABELS,
    canConnect,
    connect,
    disconnect,
    dismiss,
    getStatus,
    listDevices,
    onStatus,
    type DeviceInfo,
    type Status,
  } from "./api";

  let status = $state<Status>({ state: "not_connected", detail: "", device: null });
  let devices = $state<DeviceInfo[]>([]);
  let adbError = $state<string | null>(null);
  let camera = $state("back");
  let size = $state("1280x720");

  const idle = $derived(canConnect(status.state));

  async function refresh() {
    try {
      devices = await listDevices();
      adbError = null;
    } catch (e) {
      adbError = String(e);
    }
  }

  function start(serial: string) {
    const [width, height] = size.split("x").map(Number);
    connect(serial, { camera, width, height, fps: 30, bitrate: width >= 1920 ? 10_000_000 : 6_000_000 });
  }

  function deviceHint(d: DeviceInfo): string | null {
    if (d.state === "unauthorized") return "Accept the “Allow USB debugging?” prompt on the phone.";
    if (d.state === "offline") return "The phone is offline. Reconnect the cable.";
    return null;
  }

  onMount(() => {
    getStatus().then((s) => (status = s));
    const unlisten = onStatus((s) => (status = s));
    refresh();
    // M2 replaces this poll with adb track-devices events.
    const timer = setInterval(refresh, 2000);
    return () => {
      clearInterval(timer);
      unlisten.then((f) => f());
    };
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
      <button onclick={disconnect}>Disconnect</button>
    {:else if status.state === "error" || status.state === "disconnected"}
      <button onclick={dismiss}>Dismiss</button>
    {/if}
  </section>

  <section class="card">
    <h2>Camera</h2>
    <div class="row">
      <label>
        Lens
        <select bind:value={camera} disabled={!idle}>
          <option value="back">Back</option>
          <option value="front">Front</option>
        </select>
      </label>
      <label>
        Quality
        <select bind:value={size} disabled={!idle}>
          <option value="1280x720">720p</option>
          <option value="1920x1080">1080p</option>
        </select>
      </label>
    </div>
  </section>

  <section class="card">
    <h2>Phones</h2>
    {#if adbError}
      <p class="warn">Couldn't run adb: {adbError}</p>
    {:else if devices.length === 0}
      <p class="muted">
        No phone found. Plug it in with USB debugging on (Settings → Developer options).
      </p>
    {/if}
    <ul>
      {#each devices as d (d.serial)}
        <li>
          <div>
            <strong>{d.model ?? "Android phone"}</strong>
            <span class="tag">{d.transport === "usb" ? "USB" : "Wi-Fi"}</span>
            {#if deviceHint(d)}<p class="warn">{deviceHint(d)}</p>{/if}
          </div>
          {#if status.device === d.serial && !idle}
            <span class="muted">{LABELS[status.state]}</span>
          {:else}
            <button
              class="primary"
              disabled={!idle || d.state !== "ready"}
              onclick={() => start(d.serial)}>Connect</button>
          {/if}
        </li>
      {/each}
    </ul>
  </section>

  <p class="muted footer">
    Closing this window keeps the camera running. Quit from the tray icon.
  </p>
</main>

<style>
  main { padding: 16px; display: flex; flex-direction: column; gap: 12px; }
  h2 { font-size: 13px; text-transform: uppercase; letter-spacing: 0.04em; color: var(--muted); margin: 0 0 8px; }
  p { margin: 4px 0 0; }
  .muted { color: var(--muted); }
  .warn { color: #d97706; }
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
  .row { display: flex; gap: 16px; }
  label { display: flex; flex-direction: column; gap: 4px; color: var(--muted); font-size: 12px; }
  ul { list-style: none; margin: 0; padding: 0; }
  li { display: flex; align-items: center; justify-content: space-between; gap: 8px; padding: 8px 0; border-top: 1px solid var(--border); }
  li:first-child { border-top: none; }
  .tag { font-size: 11px; border: 1px solid var(--border); border-radius: 4px; padding: 0 5px; margin-left: 6px; color: var(--muted); }
  .footer { font-size: 12px; text-align: center; }
</style>
