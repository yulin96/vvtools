import './assets/main.css'

import { createApp } from 'vue'
import { createPinia } from 'pinia'
import App from './App.vue'
import { installTauriApi } from './lib/tauri-api'
import { router } from './router'

void installTauriApi().then(() => {
  createApp(App).use(createPinia()).use(router).mount('#app')
})
