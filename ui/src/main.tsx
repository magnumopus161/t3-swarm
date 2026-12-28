import './styles/tokens.css';
import './styles/reset.css';
import './styles/utilities.css';
import { render } from 'preact';
import { App } from './app';
import { bootstrapTransport, disposeStore, selectSwarm } from './state/store';
import { detectSurface, parseSwarmIdFromPathname } from './transport/detect';
import { WebTransport } from './transport/web-transport';
import { McpAppTransport } from './transport/mcp-app-transport';

const surface = detectSurface();
const transport = surface === 'mcp-app' ? new McpAppTransport() : new WebTransport();

if (surface === 'web') {
  window.addEventListener('popstate', () => {
    const id = parseSwarmIdFromPathname();
    if (id) void selectSwarm(id, false);
  });
}

window.addEventListener('beforeunload', () => {
  disposeStore();
});

render(<App />, document.getElementById('app')!);
void bootstrapTransport(transport);
