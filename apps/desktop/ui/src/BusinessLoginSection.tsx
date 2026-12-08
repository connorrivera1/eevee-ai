import { FormEvent, useCallback, useEffect, useState } from "react";

const BUSINESS_CREDENTIAL_ID = "meridian-business";

export interface LoginCredentialStatus {
  configured: boolean;
  credential_id: string;
  domain: string | null;
  username: string | null;
  aliases: string[];
  plaintext_exposed_to_model: boolean;
  spending_allowed: boolean;
}

async function invoke<T>(command: string, args: Record<string, unknown>): Promise<T> {
  const bridge = window.__TAURI__?.core;
  if (!bridge) throw new Error("The secure desktop runtime is unavailable.");
  return bridge.invoke<T>(command, args);
}

export default function BusinessLoginSection() {
  const [status, setStatus] = useState<LoginCredentialStatus | null>(null);
  const [domain, setDomain] = useState("");
  const [username, setUsername] = useState("");
  const [aliases, setAliases] = useState("");
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    if (!window.__TAURI__?.core) return;
    try {
      const value = await invoke<LoginCredentialStatus>("login_credential_status", {
        credentialId: BUSINESS_CREDENTIAL_ID,
      });
      setStatus(value);
      if (value.domain) setDomain(value.domain);
      if (value.username) setUsername(value.username);
      if (value.aliases.length > 0) setAliases(value.aliases.join(", "));
    } catch (cause) {
      setError(String(cause));
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  const enroll = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    setBusy(true);
    setError(null);
    try {
      const value = await invoke<LoginCredentialStatus>("enroll_login_credential", {
        credentialId: BUSINESS_CREDENTIAL_ID,
        domain,
        username,
        aliases: aliases.split(",").map((alias) => alias.trim()).filter(Boolean),
        password,
      });
      setStatus(value);
    } catch (cause) {
      setError(String(cause));
    } finally {
      // Do not leave the secret in component state after the Keychain handoff.
      setPassword("");
      setBusy(false);
    }
  };

  const remove = async () => {
    setBusy(true);
    setError(null);
    try {
      setStatus(await invoke<LoginCredentialStatus>("remove_login_credential", {
        credentialId: BUSINESS_CREDENTIAL_ID,
      }));
      setPassword("");
    } catch (cause) {
      setError(String(cause));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="controls-panel" aria-label="Business account login">
      <header className="controls-heading">
        <span>Business Login</span>
        <span className={`controls-phase${status?.configured ? " is-consented" : ""}`} role="status">
          {status === null ? "not checked" : status.configured ? "keychain ready" : "not enrolled"}
        </span>
      </header>
      <p className="controls-law">
        One local Keychain login for the business account and its aliases. E.E.V.E. receives only an opaque reference, never the password.
      </p>
      <form className="controls-login-form" onSubmit={enroll}>
        <label>
          <span>Exact login domain</span>
          <input
            type="text"
            inputMode="url"
            autoCapitalize="none"
            autoCorrect="off"
            spellCheck={false}
            placeholder="accounts.example.com"
            value={domain}
            onChange={(event) => setDomain(event.target.value)}
            required
          />
        </label>
        <label>
          <span>Primary username</span>
          <input
            type="text"
            autoCapitalize="none"
            autoCorrect="off"
            spellCheck={false}
            value={username}
            onChange={(event) => setUsername(event.target.value)}
            required
          />
        </label>
        <label>
          <span>Aliases, comma separated</span>
          <input
            type="text"
            autoCapitalize="none"
            autoCorrect="off"
            spellCheck={false}
            value={aliases}
            onChange={(event) => setAliases(event.target.value)}
          />
        </label>
        <label>
          <span>{status?.configured ? "Replace Keychain password" : "Password"}</span>
          <input
            type="password"
            autoComplete="current-password"
            value={password}
            onChange={(event) => setPassword(event.target.value)}
            required
          />
        </label>
        <div className="controls-login-actions">
          <button type="submit" className="controls-consent-start" disabled={busy || password.length === 0}>
            {busy ? "Securing…" : status?.configured ? "Update Keychain login" : "Store in Keychain"}
          </button>
          {status?.configured && (
            <button type="button" className="controls-consent-stop" disabled={busy} onClick={() => void remove()}>
              Remove login
            </button>
          )}
        </div>
      </form>
      <p className="controls-ask">
        Login only. Spending and moving money are disabled and cannot be approved.
      </p>
      {error && <p className="controls-alert" role="alert">{error}</p>}
    </section>
  );
}
