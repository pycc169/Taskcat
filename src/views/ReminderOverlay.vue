<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import whistleUrl from "../assets/samsung-whistle.mp3";
import type { Reminder } from "../types";

const VOLUME_BOOST = 2.2;

const reminder = ref<Reminder | null>(null);
const isPaused = ref(false);
const closing = ref(false);
const muted = ref(false);
const volumeSetting = ref(100);
const snoozeMinutes = ref(30);
const cardRef = ref<HTMLElement | null>(null);
const sceneRef = ref<HTMLElement | null>(null);
let resizeObserver: ResizeObserver | undefined;
let unlisten: UnlistenFn | undefined;
let unlistenVolume: UnlistenFn | undefined;
let unlistenSnooze: UnlistenFn | undefined;

function formatSnoozeLabel(minutes: number) {
  const value = Math.max(1, Math.round(minutes));
  if (value === 30) return "半小时后叫我";
  if (value < 60) return `${value}分钟后叫我`;
  if (value % 60 === 0) return `${value / 60}小时后叫我`;
  const hours = Math.floor(value / 60);
  const rest = value % 60;
  return `${hours}小时${rest}分钟后叫我`;
}

const snoozeLabel = computed(() => formatSnoozeLabel(snoozeMinutes.value));
let audio: HTMLAudioElement | null = null;
let audioCtx: AudioContext | null = null;
let gainNode: GainNode | null = null;

function applyAudioState() {
  const ratio = Math.max(0, Math.min(100, volumeSetting.value)) / 100;
  if (gainNode) {
    gainNode.gain.value = muted.value ? 0 : ratio * VOLUME_BOOST;
  } else if (audio) {
    audio.muted = muted.value;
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
  applyAudioState();
}

async function startSound() {
  try {
    ensureAudio();
    if (!audio) return;
    applyAudioState();
    if (audioCtx && audioCtx.state === "suspended") {
      await audioCtx.resume().catch(() => {});
    }
    audio.currentTime = 0;
    await audio.play().catch(() => {});
  } catch {
    // 播放失败不影响提醒弹窗显示
  }
}

function stopSound() {
  if (audio) audio.pause();
}

function toggleMute() {
  muted.value = !muted.value;
  if (!audio) ensureAudio();
  applyAudioState();
}

function showReminder(next: Reminder) {
  reminder.value = next;
  isPaused.value = false;
  muted.value = false;
  void startSound();
}

function pause() {
  isPaused.value = true;
}

function resume() {
  isPaused.value = false;
}

async function completeReminder() {
  if (!reminder.value || closing.value) return;
  closing.value = true;
  stopSound();
  try {
    await invoke("dismiss_overlay", { id: reminder.value.id, action: "close" });
  } finally {
    closing.value = false;
  }
}

async function act(action: "snooze") {
  if (!reminder.value || closing.value) return;
  closing.value = true;
  stopSound();
  try {
    await invoke("dismiss_overlay", { id: reminder.value.id, action });
  } finally {
    closing.value = false;
  }
}

async function openMain() {
  if (!reminder.value || closing.value) return;
  closing.value = true;
  stopSound();
  try {
    await invoke("dismiss_overlay", { id: reminder.value.id, action: "close" });
    await invoke("open_main_window");
  } finally {
    closing.value = false;
  }
}

function sendHitRects() {
  const rects: number[][] = [];
  for (const el of [cardRef.value, sceneRef.value]) {
    if (!el) continue;
    const rect = el.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) continue;
    rects.push(
      [rect.left, rect.top, rect.right, rect.bottom].map(
        (value) => Math.round(value * 10) / 10,
      ),
    );
  }
  void invoke("set_overlay_hit_rects", { rects }).catch(() => {});
}

watch(reminder, async (value) => {
  if (!value) {
    void invoke("set_overlay_hit_rects", { rects: [] }).catch(() => {});
    return;
  }
  await nextTick();
  sendHitRects();
  if (cardRef.value && !resizeObserver && typeof ResizeObserver !== "undefined") {
    resizeObserver = new ResizeObserver(() => sendHitRects());
    resizeObserver.observe(cardRef.value);
  }
});

onMounted(async () => {
  unlisten = await listen<Reminder>("reminder-due", (event) => {
    showReminder(event.payload);
  });
  unlistenVolume = await listen<number>("volume-changed", (event) => {
    volumeSetting.value = event.payload;
    applyAudioState();
  });
  unlistenSnooze = await listen<number>("snooze-minutes-changed", (event) => {
    snoozeMinutes.value = event.payload;
  });
  const active = await invoke<Reminder | null>("get_active_overlay");
  if (active && !reminder.value) showReminder(active);
  try {
    volumeSetting.value = await invoke<number>("get_volume");
    applyAudioState();
  } catch {
    // 使用默认音量
  }
  try {
    snoozeMinutes.value = await invoke<number>("get_snooze_minutes");
  } catch {
    // 使用默认 30 分钟
  }
});

onUnmounted(() => {
  stopSound();
  resizeObserver?.disconnect();
  void invoke("set_overlay_hit_rects", { rects: [] }).catch(() => {});
  if (unlisten) unlisten();
  if (unlistenVolume) unlistenVolume();
  if (unlistenSnooze) unlistenSnooze();
  if (audioCtx) void audioCtx.close().catch(() => {});
});
</script>

<template>
  <div
    v-if="reminder"
    class="overlay-shell"
    :class="{ 'is-paused': isPaused }"
    role="alertdialog"
    aria-live="assertive"
    @mouseenter="pause"
    @mouseleave="resume"
  >
    <div ref="sceneRef" class="overlay-scene" aria-hidden="true">
      <svg class="cat-illustration" viewBox="0 0 280 280">
        <ellipse cx="135" cy="249" rx="78" ry="14" fill="rgba(31, 22, 17, 0.16)" />

        <g class="cat-tail">
          <path
            d="M197 199c37-22 64 0 48 27-11 18-28 18-38 9"
            fill="none"
            stroke="#3a3430"
            stroke-width="17"
            stroke-linecap="round"
          />
          <path
            d="M197 199c37-22 64 0 48 27-11 18-28 18-38 9"
            fill="none"
            stroke="#f8f0e4"
            stroke-width="11"
            stroke-linecap="round"
          />
        </g>

        <g class="cat-body">
          <ellipse cx="138" cy="204" rx="67" ry="55" fill="#f8f0e4" stroke="#3a3430" stroke-width="5" />
          <path d="M106 158c7 23 8 47 7 69M169 159c-6 24-6 48-5 68" fill="none" stroke="#ded0bf" stroke-width="4" stroke-linecap="round" />
        </g>

        <g class="cat-paw">
          <ellipse cx="92" cy="222" rx="21" ry="13" fill="#fbf6ee" stroke="#3a3430" stroke-width="4" />
          <path d="M83 220h1M92 218h1M101 220h1" stroke="#a49687" stroke-width="2.5" stroke-linecap="round" />
        </g>
        <ellipse cx="177" cy="228" rx="22" ry="13" fill="#fbf6ee" stroke="#3a3430" stroke-width="4" />

        <g class="cat-head">
          <path d="M83 135 75 77l48 30c6-2 12-3 18-3s12 1 18 3l48-30-8 58c11 15 17 31 17 49 0 37-34 58-75 58s-76-21-76-58c0-18 6-34 18-49Z" fill="#fbf6ee" stroke="#3a3430" stroke-width="5" stroke-linejoin="round" />
          <path d="M83 135 75 77l48 30" fill="#edc8bd" opacity="0.65" />
          <path d="M207 135l8-58-48 30" fill="#edc8bd" opacity="0.65" />
          <path d="M105 96c8 6 17 10 27 12M181 108c11-2 20-6 28-12" fill="none" stroke="#e3d6c7" stroke-width="4" stroke-linecap="round" />

          <g class="cat-eyes">
            <ellipse cx="106" cy="150" rx="10" ry="13" fill="#3a3430" />
            <ellipse cx="171" cy="150" rx="10" ry="13" fill="#3a3430" />
            <circle cx="109" cy="145" r="3" fill="#fff" />
            <circle cx="174" cy="145" r="3" fill="#fff" />
          </g>

          <ellipse cx="96" cy="173" rx="14" ry="7" fill="#f3c7bf" opacity="0.65" />
          <ellipse cx="182" cy="173" rx="14" ry="7" fill="#f3c7bf" opacity="0.65" />
          <path d="M132 168l8 7-8 7-8-7 8-7Z" fill="#d88d86" />
          <path d="M139 181c-4 7-12 11-20 5M139 181c4 7 12 11 20 5" fill="none" stroke="#5a4b41" stroke-width="3" stroke-linecap="round" />
          <path d="M87 170l-28-5M88 179l-28 5M189 170l28-5M188 179l28 5" fill="none" stroke="#8d7d70" stroke-width="2.5" stroke-linecap="round" />
        </g>

        <g class="cat-bell">
          <path d="M110 194c5 9 11 14 24 17M166 194c-5 9-11 14-24 17" fill="none" stroke="#d17d68" stroke-width="5" stroke-linecap="round" />
          <circle cx="138" cy="214" r="12" fill="#e7b24b" stroke="#3a3430" stroke-width="3.5" />
          <circle cx="138" cy="211" r="2.5" fill="#7d5b1d" />
          <path d="M138 218v4" stroke="#7d5b1d" stroke-width="2.5" stroke-linecap="round" />
        </g>
      </svg>
    </div>

    <section ref="cardRef" class="notice-card">
      <button
        type="button"
        class="mute-button"
        :class="{ 'is-muted': muted }"
        :disabled="closing"
        :aria-label="muted ? '恢复声音' : '静音'"
        :title="muted ? '恢复声音' : '静音'"
        @click="toggleMute"
      >
        <svg v-if="!muted" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M11 5 6 9H3v6h3l5 4V5Z" fill="currentColor" stroke="none" />
          <path d="M15.5 8.5a5 5 0 0 1 0 7" />
          <path d="M18.5 5.5a9 9 0 0 1 0 13" />
        </svg>
        <svg v-else viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M11 5 6 9H3v6h3l5 4V5Z" fill="currentColor" stroke="none" />
          <path d="m16 9 5 6M21 9l-5 6" />
        </svg>
      </button>
      <p class="notice-eyebrow">Taskcat 来啦</p>
      <h2 class="notice-title">{{ reminder.title }}</h2>
      <p v-if="reminder.message" class="notice-message">{{ reminder.message }}</p>
      <div class="notice-actions">
        <button type="button" class="notice-action" :disabled="closing" @click="openMain">
          打开主界面
        </button>
        <button type="button" class="notice-action is-primary" :disabled="closing" @click="act('snooze')">
          {{ snoozeLabel }}
        </button>
        <button type="button" class="notice-action" :disabled="closing" @click="completeReminder">
          已完成
        </button>
      </div>
    </section>

    <span class="hover-hint">移开鼠标继续，点「已完成」关闭</span>
  </div>
</template>

