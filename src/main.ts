import '@fontsource-variable/golos-text'
import '@fontsource-variable/sofia-sans-extra-condensed'
import './app.css'
import { mount } from 'svelte'
import App from './App.svelte'

mount(App, { target: document.getElementById('app')! })
