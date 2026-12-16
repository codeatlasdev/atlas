/**
 * The "use your own provider" form (gateway URL, API format, key, model) with its connection test and save, shared by
 * the onboarding engine step and the server's settings (Settings → Atlas Crew), where a provider belongs: it is the
 * config of an engine for EVERY crewmate on that server. Saving writes files on the crew server and runs a connection
 * check (`remoteAgent.ts`); what happens after a save (engine Ready, a toast) is the caller's.
 */
import { errText } from "#lib/api.ts";
import type { ApiFormat } from "#lib/crew/providerConfig.ts";
import { probeProvider, readProviderConfig, saveAndCheckProvider } from "#lib/crew/remoteAgent.ts";

const DEFAULT_BASE_URL = "https://openrouter.ai/api/v1";

export class ProviderForm {
	// A test result says whether THESE coordinates answered: changing any of them makes it stale, so it goes.
	private _baseUrl = $state(DEFAULT_BASE_URL);
	private _format = $state<ApiFormat>("openai");
	private _apiKey = $state("");
	get baseUrl() {
		return this._baseUrl;
	}
	set baseUrl(v: string) {
		if (v !== this._baseUrl) this.testResult = null;
		this._baseUrl = v;
	}
	get format() {
		return this._format;
	}
	set format(v: ApiFormat) {
		if (v !== this._format) this.testResult = null;
		this._format = v;
	}
	get apiKey() {
		return this._apiKey;
	}
	set apiKey(v: string) {
		if (v !== this._apiKey) this.testResult = null;
		this._apiKey = v;
	}
	model = $state("");
	testing = $state(false);
	testResult = $state<{ ok: boolean; text: string } | null>(null);
	saving = $state(false);
	saveError = $state("");
	/** The saved provider is being read from the server. */
	loading = $state(false);
	/** The server already has a custom provider for the engine this form was loaded for. */
	configured = $state(false);
	private loadSeq = 0;

	/**
	 * Fill the form from what `hostKey` has saved for `agentId` (URL, format and model; the key is never read back, so
	 * it stays blank and must be typed to save). A server with none gives the blank form. A failed read is thrown for
	 * the caller to show: a form that looked blank would invite overwriting a provider nobody could see.
	 */
	async load(hostKey: string, agentId: string): Promise<void> {
		const mine = ++this.loadSeq;
		this.loading = true;
		try {
			const saved = await readProviderConfig(hostKey, agentId);
			if (mine !== this.loadSeq) return;
			this.reset();
			this.configured = saved !== null;
			if (saved) {
				this.baseUrl = saved.baseUrl;
				this.format = saved.apiFormat;
				this.model = saved.model;
			}
		} finally {
			if (mine === this.loadSeq) this.loading = false;
		}
	}

	/** Test needs a URL and a key. */
	get canTest() {
		return !this.testing && !!this.baseUrl.trim() && !!this.apiKey.trim();
	}

	/** Save needs a URL, a key and a model. */
	get canSave() {
		return !this.saving && !!this.baseUrl.trim() && !!this.model.trim() && !!this.apiKey.trim();
	}

	/** Forget the last test and save error (switching engines or reopening the form). */
	resetFeedback() {
		this.testResult = null;
		this.saveError = "";
	}

	/** Back to a blank form (nothing is read back from the crewmate record). */
	reset() {
		this.configured = false;
		this.baseUrl = DEFAULT_BASE_URL;
		this.format = "openai";
		this.apiKey = "";
		this.model = "";
		this.resetFeedback();
	}

	async test() {
		if (!this.canTest) return;
		this.testing = true;
		this.testResult = null;
		try {
			this.testResult = await probeProvider(this.baseUrl, this.apiKey);
		} catch (e) {
			this.testResult = { ok: false, text: errText(e) };
		} finally {
			this.testing = false;
		}
	}

	/** Write the provider config for `agentId` on crew server `hostKey` and check it answers. True when it does; the
	 * key is then cleared from the form. On failure the reason is in `saveError`. */
	async save(hostKey: string | undefined, agentId: string | undefined): Promise<boolean> {
		if (!hostKey || !agentId || !this.canSave) return false;
		this.saving = true;
		this.saveError = "";
		try {
			await saveAndCheckProvider(hostKey, agentId, {
				baseUrl: this.baseUrl.trim(),
				apiFormat: this.format,
				model: this.model.trim(),
				apiKey: this.apiKey.trim(),
			});
			this.apiKey = "";
			this.configured = true;
			return true;
		} catch (e) {
			this.saveError = errText(e);
			return false;
		} finally {
			this.saving = false;
		}
	}
}
