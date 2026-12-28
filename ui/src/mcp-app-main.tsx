import './styles/tokens.css';
import './styles/reset.css';
import './styles/utilities.css';
import { render } from 'preact';
import { App } from './app';
import { bootstrapTransport, disposeStore } from './state/store';
import { McpAppTransport } from './transport/mcp-app-transport';

const transport = new McpAppTransport();

window.addEventListener('beforeunload', () => {
  disposeStore();
});

render(<App />, document.getElementById('app')!);
void bootstrapTransport(transport);
