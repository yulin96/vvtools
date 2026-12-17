import './assets/main.css'

import { createApp } from 'vue'
import { createPinia } from 'pinia'
import App from './App.vue'
import { installTauriApi, isTauriRuntime } from './lib/tauri-api'
import { router } from './router'

if (isTauriRuntime()) {
  window.addEventListener('contextmenu', (event) => event.preventDefault(), true)
}

void installTauriApi().then(() => {
  createApp(App).use(createPinia()).use(router).mount('#app')
})
