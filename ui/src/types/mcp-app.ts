// SEP-1865 (io.modelcontextprotocol/ui) JSON-RPC 2.0 window.postMessage bridge types.

export interface JsonRpcRequest {
  jsonrpc: '2.0';
  id: number | string;
  method: string;
  params?: Record<string, unknown>;
}

export interface JsonRpcNotification {
  jsonrpc: '2.0';
  method: string;
  params?: Record<string, unknown>;
}

export interface JsonRpcError {
  code: number;
  message: string;
  data?: unknown;
}

export interface JsonRpcSuccessResponse<T = unknown> {
  jsonrpc: '2.0';
  id: number | string;
  result: T;
}

export interface JsonRpcErrorResponse {
  jsonrpc: '2.0';
  id: number | string;
  error: JsonRpcError;
}

export type JsonRpcMessage =
  | JsonRpcRequest
  | JsonRpcNotification
  | JsonRpcSuccessResponse
  | JsonRpcErrorResponse;

export interface McpHostContext {
  theme?: 'light' | 'dark';
  styles?: {
    variables?: Record<string, string>;
  };
  viewport?: {
    width?: number;
    height?: number;
  };
  platform?: string;
}

export interface McpInitializeResult {
  protocolVersion: string;
  hostContext?: McpHostContext;
  capabilities?: Record<string, unknown>;
}

export interface McpToolCallResult {
  content?: Array<{ type: string; text?: string }>;
  structuredContent?: unknown;
  isError?: boolean;
}
