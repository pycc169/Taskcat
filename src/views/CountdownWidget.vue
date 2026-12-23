<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import whistleUrl from "../assets/samsung-whistle.mp3";
import type { Countdown } from "../types";

const VOLUME_BOOST = 2.2;

const countdown = ref<Countdown | null>(null);
const now = ref(Date.now());
const busy = ref(false);
const volumeSetting = ref(100);
const collapsed = ref(false);

let clockTimer: number | undefined;
let unlistenChanged: UnlistenFn | undefined;
let unlistenFinished: UnlistenFn | undefined;
let unlistenVolume: UnlistenFn | undefined;
let unlistenCollapsed: UnlistenFn | undefined;
let audio: HTMLAudioElement | null = null;
let audioCtx: AudioContext | null = null;
let gainNode: GainNode | null = null;

function pad(value: number) {
  return String(value).padStart(2, "0");
}

const displaySeconds = computed(() => {
  const item = countdown.value;
  if (!item) return 0;
  if (item.running && item.endAt) {
    const end = new Date(item.endAt).getTime();
    if (!Number.isNaN(end)) {
      return Math.max(0, Math.ceil((end - now.value) / 1000));
    }
  }
  return Math.max(0, item.remainingSeconds);
});

const displayTime = computed(() => {
  const total = displaySeconds.value;
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const seconds = total % 60;
  return `${pad(hours)}:${pad(minutes)}:${pad(seconds)}`;
});

function applyGain() {
  if (!audio) return;
  const ratio = Math.max(0, Math.min(100, volumeSetting.value)) / 100;
  if (gainNode) {
    gainNode.gain.value = ratio * VOLUME_BOOST;
  } else {
    audio.volume = ratio;
  }
}

function ensureAudio() {
  if (audio) return;
  audio = new Audio(whistleUrl);
  audio.preload = "auto";
  audio.loop = true;
  audio.volume = 1;
  try {
    const Ctx = window.AudioContext;
    if (Ctx) {
      audioCtx = new Ctx();
      const source = audioCtx.createMediaElementSource(audio);
      gainNode = audioCtx.createGain();
      source.connect(gainNode);
      gainNode.connect(audioCtx.destination);
    }
  } catch {
    audioCtx = null;
    gainNode = null;
  }
  applyGain();
}

async function startSound() {
  try {
    ensureAudio();
    if (!audio) return;
    applyGain();
    if (audioCtx && audioCtx.state === "suspended") {
      await audioCtx.resume().catch(() => {});
    }
    audio.currentTime = 0;
    await audio.play().catch(() => {});
  } catch {
    // 播放失败不影响倒计时显示
  }
}

function stopSound() {
  if (audio) audio.pause();
}

function applyCountdown(next: Countdown | null) {
  countdown.value = next;
  if (!next || !next.finished) stopSound();
}

async function toggleRun() {
  const item = countdown.value;
  if (!item || busy.value) return;
  busy.value = true;
  if (item.running) stopSound();
  try {
    const updated = await invoke<Countdown>(
      item.running ? "pause_countdown" : "start_countdown",
      { id: item.id }
    );
    applyCountdown(updated);
  } finally {
    busy.value = false;
  }
}

async function reset() {
  const item = countdown.value;
  if (!item || busy.value) return;
  busy.value = true;
  stopSound();
  try {
    const updated = await invoke<Countdown>("reset_countdown", { id: item.id });
    applyCountdown(updated);
  } finally {
    busy.value = false;
  }
}

async function openMain() {
  await invoke("open_main_window");
}

async function hideWidget() {
  stopSound();
  await invoke("hide_countdown_window");
}

async function expandWidget() {
  await invoke("expand_countdown_window");
}

async function collapseToIcon() {
  await invoke("collapse_countdown_manually");
}

interface IconPress {
  startX: number;
  startY: number;
  lastX: number;
  lastY: number;
  moved: boolean;
}

let iconPress: IconPress | null = null;

function onIconPointerDown(event: PointerEvent) {
  if (event.button !== 0) return;
  iconPress = {
    startX: event.screenX,
    startY: event.screenY,
    lastX: event.screenX,
    lastY: event.screenY,
    moved: false
  };
  window.addEventListener("pointermove", onIconPointerMove);
  window.addEventListener("pointerup", onIconPointerUp, { once: true });
  window.addEventListener("pointercancel", onIconPointerCancel, { once: true });
}

function onIconPointerMove(event: PointerEvent) {
  if (!iconPress) return;
  const totalDx = event.screenX - iconPress.startX;
  const totalDy = event.screenY - iconPress.startY;
  if (!iconPress.moved && Math.hypot(totalDx, totalDy) < 5) return;
  iconPress.moved = true;
  const dx = event.screenX - iconPress.lastX;
  const dy = event.screenY - iconPress.lastY;
  iconPress.lastX = event.screenX;
  iconPress.lastY = event.screenY;
  const ratio = window.devicePixelRatio || 1;
  void invoke("move_countdown_icon", { dx: dx * ratio, dy: dy * ratio });
}

async function onIconPointerUp() {
  window.removeEventListener("pointermove", onIconPointerMove);
  window.removeEventListener("pointercancel", onIconPointerCancel);
  const wasDrag = iconPress?.moved ?? false;
  iconPress = null;
  if (wasDrag) {
    await invoke("finish_countdown_icon_drag");
  } else {
    await expandWidget();
  }
}

function onIconPointerCancel() {
  window.removeEventListener("pointermove", onIconPointerMove);
  iconPress = null;
}

onMounted(async () => {
  clockTimer = window.setInterval(() => {
    now.value = Date.now();
  }, 200);
  unlistenChanged = await listen<Countdown | null>("countdown-changed", (event) => {
    applyCountdown(event.payload);
  });
  unlistenFinished = await listen<string>("countdown-finished", (event) => {
    if (!countdown.value || countdown.value.id === event.payload) {
      void startSound();
    }
  });
  unlistenVolume = await listen<number>("volume-changed", (event) => {
    volumeSetting.value = event.payload;
    applyGain();
  });
  unlistenCollapsed = await listen<boolean>("countdown-collapsed", (event) => {
    collapsed.value = event.payload;
  });
  try {
    collapsed.value = await invoke<boolean>("get_countdown_collapsed");
  } catch {
    // 默认按展开状态显示
  }
  try {
    volumeSetting.value = await invoke<number>("get_volume");
    applyGain();
  } catch {
    // 使用默认音量
  }
  try {
    const active = await invoke<Countdown | null>("get_active_countdown");
    applyCountdown(active);
  } catch {
    // 初始加载失败时等待后续事件
  }
});

onUnmounted(() => {
  if (clockTimer) window.clearInterval(clockTimer);
  window.removeEventListener("pointermove", onIconPointerMove);
  window.removeEventListener("pointerup", onIconPointerUp);
  window.removeEventListener("pointercancel", onIconPointerCancel);
  stopSound();
  if (unlistenChanged) unlistenChanged();
  if (unlistenFinished) unlistenFinished();
  if (unlistenVolume) unlistenVolume();
  if (unlistenCollapsed) unlistenCollapsed();
  if (audioCtx) void audioCtx.close().catch(() => {});
});
</script>

<template>
  <div v-if="collapsed" class="countdown-collapsed-shell">
    <button
      type="button"
      class="countdown-collapsed-button"
      title="点击展开倒计时，也可拖动"
      aria-label="展开倒计时"
      @pointerdown="onIconPointerDown"
    >
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
        <circle cx="12" cy="12" r="8.5" />
        <path d="M12 7.6V12l2.9 1.9" />
      </svg>
    </button>
  </div>

  <div v-else class="countdown-shell" data-tauri-drag-region>
    <div class="countdown-top">
      <button type="button" class="countdown-tool" title="打开主界面" aria-label="打开主界面" @click="openMain">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <rect x="4" y="4" width="16" height="16" rx="2.5" />
          <path d="M9 15l6-6M10 9h5v5" />
        </svg>
      </button>
      <div class="countdown-top-right">
        <button type="button" class="countdown-tool" title="收为小圆图标" aria-label="收为小圆图标" @click="collapseToIcon">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
            <path d="M4 9h5V4M20 9h-5V4M4 15h5v5M20 15h-5v5" />
          </svg>
        </button>
        <button type="button" class="countdown-tool" title="隐藏悬浮窗" aria-label="隐藏悬浮窗" @click="hideWidget">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true">
            <path d="M6 6l12 12M18 6L6 18" />
          </svg>
        </button>
      </div>
    </div>

    <p class="countdown-title" data-tauri-drag-region>{{ countdown?.title || "倒计时" }}</p>
    <div class="countdown-time" data-tauri-drag-region>{{ displayTime }}</div>

    <div class="countdown-controls">
      <button
        type="button"
        class="countdown-control is-primary"
        :disabled="busy || !countdown"
        :title="countdown?.running ? '暂停' : '开始计时'"
        :aria-label="countdown?.running ? '暂停' : '开始计时'"
        @click="toggleRun"
      >
        <svg v-if="countdown?.running" viewBox="0 0 24 24" aria-hidden="true">
          <rect x="7" y="5" width="3.6" height="14" rx="1.2" fill="currentColor" />
          <rect x="13.4" y="5" width="3.6" height="14" rx="1.2" fill="currentColor" />
        </svg>
        <svg v-else viewBox="0 0 24 24" aria-hidden="true">
          <path d="M8 5.2v13.6L19 12 8 5.2Z" fill="currentColor" />
        </svg>
      </button>
      <button
        type="button"
        class="countdown-control"
        :disabled="busy || !countdown"
        title="复位"
        aria-label="复位"
        @click="reset"
      >
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M5.5 12a6.5 6.5 0 1 0 2-4.7" />
          <path d="M5 5.2v4h4" />
        </svg>
      </button>
    </div>
  </div>
</template>