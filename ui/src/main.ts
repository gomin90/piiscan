import { mount } from 'svelte';
import App from './App.svelte';
import './app.css';

async function bootstrap(): Promise<void> {
  // Plain-browser dev (no Tauri shell): install the in-memory IPC fallback so
  // every view is clickable. The dynamic import sits behind import.meta.env.DEV,
  // so production/Tauri builds strip it entirely.
  const hasTauri = '__TAURI_INTERNALS__' in window;
  if (!hasTauri && import.meta.env.DEV) {
    const { installDevMock } = await import('./lib/dev-mock');
    installDevMock();
  }
  mount(App, { target: document.getElementById('app')! });
}

void bootstrap();