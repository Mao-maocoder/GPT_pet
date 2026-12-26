// Keep stdout empty: the pet has no say in tool calls or approval decisions.
const http = require('node:http');

function summarize({ hook_event_name, turn_id, tool_use_id, tool_name }) {
  const event = {
    UserPromptSubmit: 'prompt',
    PreToolUse: tool_name === 'Bash' ? 'shell' : 'edit',
    PostToolUse: 'after',
    PermissionRequest: 'permission',
    Stop: 'stop',
    Interrupt: 'interrupt',
  }[hook_event_name];
  if (!event || !turn_id) throw new Error('Missing Codex event or turn_id');
  const call = ['edit', 'shell', 'after'].includes(event) ? tool_use_id : undefined;
  return { event, turn: turn_id, call };
}

function notify(event) {
  const body = JSON.stringify(event);
  const req = http.request({
    host: '127.0.0.1', port: 17340, method: 'POST', path: '/codex/v1',
    agent: false, headers: { 'Content-Type': 'application/json',
      'Content-Length': Buffer.byteLength(body), 'X-Dragon-Pet': '1' },
    signal: AbortSignal.timeout(600),
  }, res => {
    res.resume();
    if (res.statusCode !== 200) {
      console.error('Dragon Pet HTTP', res.statusCode);
      process.exitCode = 1;
    }
  });
  req.on('error', error => {
    // The desktop pet is optional and may be closed.
    if (error.code === 'ECONNREFUSED') return;
    console.error(error);
    process.exitCode = 1;
  });
  req.end(body);
}

if (require.main === undefined || require.main === module) {
  let input = '';
  process.stdin.setEncoding('utf8');
  process.stdin.on('data', chunk => { input += chunk; });
  process.stdin.on('end', () => notify(summarize(JSON.parse(input))));
}

module.exports = { summarize };
