// Activation test for the VS Code extension (#569).
//
// Loads the compiled extension and the real bundled vscode-languageclient,
// and spawns the real `markdown-oxide` server found on PATH (the same lookup
// the extension does for users). Only the `vscode` module is stubbed. Its
// command registry throws on duplicate ids exactly like VS Code's, which is
// what aborted client startup in #569 ("command 'moxide.findReferences'
// already exists").
//
// Run from vscode-extension/ after `npm run compile`, with the server on PATH:
//   PATH=/path/to/dir-with-markdown-oxide:$PATH npm run test:activation

import * as assert from 'assert';
import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
// eslint-disable-next-line @typescript-eslint/no-var-requires
const Module = require('module');

class Disposable {
	constructor(private readonly onDispose?: () => void) {}
	dispose() { this.onDispose?.(); }
	static from(...ds: { dispose(): void }[]) { return new Disposable(() => ds.forEach((d) => d.dispose())); }
}

class EventEmitter<T> {
	private listeners: ((e: T) => void)[] = [];
	event = (cb: (e: T) => void) => { this.listeners.push(cb); return new Disposable(); };
	fire(e: T) { this.listeners.forEach((cb) => cb(e)); }
	dispose() { this.listeners = []; }
}

class Uri {
	constructor(readonly scheme: string, readonly path: string) {}
	get fsPath() { return this.path; }
	static file(p: string) { return new Uri('file', p); }
	static parse(s: string) { return s.startsWith('file://') ? new Uri('file', decodeURIComponent(s.slice(7))) : new Uri('unknown', s); }
	static joinPath(u: Uri, ...ps: string[]) { return new Uri(u.scheme, path.join(u.path, ...ps)); }
	toString() { return `file://${this.path}`; }
	toJSON() { return this.toString(); }
}

/** Callable, constructible catch-all for the many APIs the client only wires up. */
function stub(name: string): any {
	const target: any = function () { /* stub */ };
	return new Proxy(target, {
		get(t, p) {
			if (p === 'then') return undefined;
			if (p === Symbol.toPrimitive) return () => `<stub ${name}>`;
			if (typeof p === 'string' && p.startsWith('on')) return () => new Disposable();
			if (!(p in t)) t[p] = stub(`${name}.${String(p)}`);
			return t[p];
		},
		apply: () => stub(`${name}()`),
		construct: () => stub(`new ${name}`),
	});
}

function withFallback(obj: Record<string, any>, name: string): any {
	return new Proxy(obj, {
		get(t, p) {
			if (p in t) return t[p as string];
			if (typeof p === 'string' && p.startsWith('on')) return () => new Disposable();
			return stub(`${name}.${String(p)}`);
		},
	});
}

interface FakeVscode {
	api: any;
	commands: Map<string, (...args: any[]) => any>;
	executed: string[];
	errors: string[];
	output: string[];
}

function fakeVscode(vault: string): FakeVscode {
	const commands = new Map<string, (...args: any[]) => any>();
	const executed: string[] = [];
	const errors: string[] = [];
	const output: string[] = [];
	const outputChannel = new Proxy({}, {
		get(_t, p) {
			if (['appendLine', 'append', 'info', 'warn', 'error', 'debug', 'trace'].includes(p as string)) {
				return (...a: unknown[]) => { output.push(a.map(String).join(' ')); };
			}
			if (['show', 'hide', 'clear', 'dispose', 'replace'].includes(p as string)) return () => { /* noop */ };
			if (p === 'name') return 'Markdown Oxide';
			if (p === 'logLevel') return 2;
			if (typeof p === 'string' && p.startsWith('on')) return () => new Disposable();
			return undefined;
		},
	});
	const api = withFallback({
		version: '1.95.0',
		env: { appName: 'Visual Studio Code', language: 'en', machineId: 'test', sessionId: 'test', uiKind: 1 },
		Disposable,
		EventEmitter,
		Uri,
		CancellationError: class CancellationError extends Error {},
		CancellationTokenSource: class {
			token = { isCancellationRequested: false, onCancellationRequested: () => new Disposable() };
			cancel() { /* noop */ }
			dispose() { /* noop */ }
		},
		commands: {
			registerCommand(id: string, cb: (...args: any[]) => any) {
				// Same message VS Code's CommandsRegistry throws.
				if (commands.has(id)) throw new Error(`command '${id}' already exists`);
				commands.set(id, cb);
				return new Disposable(() => commands.delete(id));
			},
			executeCommand: async (id: string) => { executed.push(id); },
			getCommands: async () => [...commands.keys()],
		},
		window: withFallback({
			createOutputChannel: () => outputChannel,
			showErrorMessage: async (m: string) => { errors.push(m); return undefined; },
			showWarningMessage: async (m: string) => { errors.push(m); return undefined; },
			showInformationMessage: async () => undefined,
		}, 'window'),
		workspace: withFallback({
			workspaceFolders: [{ uri: Uri.file(vault), name: 'vault', index: 0 }],
			textDocuments: [],
			getConfiguration: () => ({ get: (_k: string, d: unknown) => d, has: () => false, inspect: () => undefined, update: async () => undefined }),
			createFileSystemWatcher: () => ({ onDidCreate: () => new Disposable(), onDidChange: () => new Disposable(), onDidDelete: () => new Disposable(), dispose() { /* noop */ } }),
			getWorkspaceFolder: () => undefined,
			fs: { stat: async (u: Uri) => fs.promises.stat(u.fsPath), createDirectory: async () => undefined, rename: async () => undefined },
		}, 'workspace'),
	}, 'vscode');
	return { api, commands, executed, errors, output };
}

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

describe('extension activation against the markdown-oxide server on PATH (#569)', function () {
	this.timeout(30000);

	let vault: string;
	let fake: FakeVscode;
	let ext: any;
	let originalLoad: any;
	const unhandled: string[] = [];
	const onUnhandled = (e: any) => { unhandled.push(String(e?.message ?? e)); };

	before(async () => {
		vault = fs.mkdtempSync(path.join(os.tmpdir(), 'moxide-activation-'));
		fs.writeFileSync(path.join(vault, 'a.md'), '# A\n\nSee [[b]].\n');
		fs.writeFileSync(path.join(vault, 'b.md'), '# B\n');
		fake = fakeVscode(vault);
		originalLoad = Module._load;
		Module._load = function (request: string, ...rest: unknown[]) {
			return request === 'vscode' ? fake.api : originalLoad.call(this, request, ...rest);
		};
		process.on('unhandledRejection', onUnhandled);
		ext = require('../extension');
		await ext.activate({
			subscriptions: [] as { dispose(): void }[],
			globalStorageUri: Uri.file(path.join(vault, '.storage')),
			asAbsolutePath: (p: string) => p,
		});
		// Give the client time to finish feature initialization (and, before
		// the fix, to go through its restart attempts).
		await sleep(2000);
	});

	after(() => {
		Module._load = originalLoad;
		process.removeListener('unhandledRejection', onUnhandled);
		fs.rmSync(vault, { recursive: true, force: true });
	});

	it('starts the language client without errors', () => {
		const failures = fake.output.filter((l) => /already exists|initialization failed|couldn't create connection/i.test(l));
		assert.deepStrictEqual(failures, [], `client output:\n${fake.output.join('\n')}`);
		assert.deepStrictEqual(fake.errors, [], 'no error notifications');
		assert.deepStrictEqual(unhandled, [], 'no unhandled rejections');
	});

	it('registers every command the server advertises', () => {
		for (const id of ['apply_edits', 'jump', 'moxide.findReferences', 'today', 'markdown-oxide.semanticJump']) {
			assert.ok(fake.commands.has(id), `command ${id} registered; have: ${[...fake.commands.keys()].join(', ')}`);
		}
	});

	it('opens moxide.findReferences as a local peek view', async () => {
		await fake.commands.get('moxide.findReferences')!({
			uri: `file://${vault}/a.md`,
			position: { line: 0, character: 0 },
			locations: [],
		});
		assert.deepStrictEqual(fake.executed, ['editor.action.peekLocations']);
	});

	it('stops the server cleanly', async () => {
		const result = await Promise.race([
			ext.deactivate().then(() => 'stopped'),
			sleep(5000).then(() => 'timed out'),
		]);
		assert.strictEqual(result, 'stopped');
		const stopErrors = fake.output.filter((l) => /Stopping server failed|Stopping server timed out/.test(l));
		assert.deepStrictEqual(stopErrors, [], `client output:\n${fake.output.join('\n')}`);
	});
});
