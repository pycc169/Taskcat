<script setup lang="ts">
import MainApp from "./views/MainApp.vue";
import ReminderOverlay from "./views/ReminderOverlay.vue";
import CountdownWidget from "./views/CountdownWidget.vue";

const hash = window.location.hash;
const isCountdown = hash.includes("countdown");
const isOverlay = hash.includes("overlay");
</script>

<template>
  <CountdownWidget v-if="isCountdown" />
  <ReminderOverlay v-else-if="isOverlay" />
  <MainApp v-else />
</template>

