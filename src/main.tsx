import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import { GlassSystemProvider } from 'open-glass-ui'
import App from './App'
import { isMac } from './platform'
import './index.css'

document.documentElement.classList.toggle('mac', isMac)

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <GlassSystemProvider theme={{ className: 'studio', appearance: 'system' }}>
      <App />
    </GlassSystemProvider>
  </StrictMode>,
)
