import { createApp } from "vue";
import App from "./App.vue";
import "./styles.css";

if (window.location.hash.includes("overlay")) {
  document.documentElement.classList.add("overlay-mode");
  document.body.classList.add("overlay-body");
} else if (window.location.hash.includes("countdown")) {
  document.documentElement.classList.add("countdown-mode");
  document.body.classList.add("countdown-body");
}

createApp(App).mount("#app");

