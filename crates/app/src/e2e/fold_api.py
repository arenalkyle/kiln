"""Stand-in model for the folding trial (e2e/fold.rs): a local Messages API that answers from a
script, so a real Claude Code runs with no real model and no cost. Writes its port to argv[1]."""
import json, os, sys, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


def bash(command, note):
    return ('Bash', dict(command=command, description=note))


def plans(work):
    answer = ''.join(f'- ANSWERROW {i}\n' for i in range(1, 21))
    edited = ''.join(f'EDITROW {i}\n' for i in range(1, 9))
    ask = dict(question='Which colour do you want?', header='Colour', multiSelect=False,
               options=[dict(label=a, description=b) for a, b in (('Red', 'warm'), ('Blue', 'cold'))])
    return {
        'TWO': ([bash('seq 1 40', 'count'), bash('seq 1 40', 'count'),
                 ('Write', dict(file_path=os.path.join(work, 'edit.txt'), content=edited)),
                 ('Edit', dict(file_path=os.path.join(work, 'edit.txt'), old_string='EDITROW 4\n',
                               new_string='EDITROW four\n'))], answer),
        'PERM': ([bash('mkdir madedir', 'make a folder')], 'PERMDONE'),
        'ASK': ([('AskUserQuestion', dict(questions=[ask]))], 'ASKDONE'),
        'TALL': ([bash('for i in $(seq 1 60); do echo tall$i; sleep 0.1; done', 'count slowly')], 'TALLDONE'),
        'SUB': ([('Agent', dict(description='slow helper', prompt='SUBAGENT-MARK do it',
                                subagent_type='general-purpose'))], 'SUBDONE'),
    }


class Api(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        self.send_response(404)
        self.send_header('content-length', '0')
        self.end_headers()

    do_HEAD = do_GET

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers['content-length'])) or b'{}')
        if 'count_tokens' in self.path or '/messages' not in self.path:
            return self.do_GET()
        messages = body['messages']

        def blocks(m, kind):
            if isinstance(m['content'], str):
                return [dict(type='text', text=m['content'])] if kind == 'text' else []
            return [c for c in m['content'] if c.get('type') == kind]

        sub = any('SUBAGENT-MARK' in c['text'] for c in blocks(messages[0], 'text'))
        main = len(body.get('tools', [])) > 3 and not sub
        plan, start = None, 0
        for i, m in enumerate(messages):
            for c in blocks(m, 'text') if m['role'] == 'user' else []:
                for name in ('TWO', 'PERM', 'ASK', 'TALL', 'SUB'):
                    if 'PLAN' + name in c['text']:
                        plan, start = name, i
        done = sum(len(blocks(m, 'tool_result')) for m in messages[0 if sub else start:])
        calls, text = plans(os.getcwd()).get(plan, ([], 'ok'))
        tool = None
        if sub:
            tool = bash('sleep 8; seq 1 12', 'inside agent') if done == 0 else None
            text = 'helper finished'
        elif main and done < len(calls):
            tool = calls[done]
        elif not main:
            text = 'ok summary'
        self.send_response(200)
        self.send_header('content-type', 'text/event-stream')
        self.send_header('connection', 'close')
        self.end_headers()

        def event(kind, **data):
            data = json.dumps(dict(type=kind, **data))
            self.wfile.write(f'event: {kind}\ndata: {data}\n\n'.encode())
            self.wfile.flush()

        def block(index, start, *deltas):
            event('content_block_start', index=index, content_block=start)
            for delta in deltas:
                event('content_block_delta', index=index, delta=delta)
                time.sleep(0.05)
            event('content_block_stop', index=index)

        try:
            usage = dict(input_tokens=1, output_tokens=1)
            event('message_start', message=dict(id=f'msg_{time.time_ns()}', type='message', role='assistant',
                                                model=body.get('model'), content=[], stop_reason=None, usage=usage))
            index = 0
            if main and plan:
                thought = ''.join(f'THOUGHTROW {i}\n' for i in range(1, 6))
                block(0, dict(type='thinking', thinking='', signature=''),
                      dict(type='thinking_delta', thinking=thought),
                      dict(type='signature_delta', signature='c2ln'))
                index = 1
            if tool:
                block(index, dict(type='tool_use', id=f'toolu_{time.time_ns()}', name=tool[0], input={}),
                      dict(type='input_json_delta', partial_json=json.dumps(tool[1])))
            else:
                block(index, dict(type='text', text=''),
                      *[dict(type='text_delta', text=line) for line in text.splitlines(True)])
            event('message_delta', delta=dict(stop_reason='tool_use' if tool else 'end_turn', stop_sequence=None),
                  usage=dict(output_tokens=1))
            event('message_stop')
        except OSError:
            pass


server = ThreadingHTTPServer(('127.0.0.1', 0), Api)
with open(sys.argv[1], 'w') as out:
    out.write(str(server.server_address[1]))
server.serve_forever()
