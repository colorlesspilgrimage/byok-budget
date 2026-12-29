import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import App from './App';
import { getDefaultIpc } from './lib/ipc';
import './index.css';

async function bootstrap() {
  const ipc = await getDefaultIpc();
  createRoot(document.getElementById('root')!).render(
    <StrictMode>
      <App ipc={ipc} />
    </StrictMode>,
  );
}

void bootstrap();
