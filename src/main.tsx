import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import { GlassSystemProvider } from 'open-glass-ui'
import App from './App'
import './index.css'

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <GlassSystemProvider theme={{ className: 'studio', appearance: 'dark', theme: { accent: '#0070d1' } }}>
      <App />
    </GlassSystemProvider>
  </StrictMode>,
)
