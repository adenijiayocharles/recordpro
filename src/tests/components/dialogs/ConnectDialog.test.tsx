// @vitest-environment jsdom
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));
vi.mock("@/lib/api", async () => {
  const actual = await vi.importActual<typeof import("@/lib/api")>("@/lib/api");
  return {
    ...actual,
    api: {
      secretStatus: vi.fn(() => Promise.resolve({ password: true, ssh_secret: false })),
      testConnection: vi.fn(() => Promise.resolve({ version: "16.1", millis: 12 })),
      testTunnel: vi.fn(),
    },
  };
});
import { ConnectDialog } from "@/components/dialogs/ConnectDialog";
import { api, blankConfig } from "@/lib/api";

afterEach(cleanup);

const noop = () => undefined;
const saveStub = () => Promise.resolve({ id: "x", error: null });

describe("ConnectDialog", () => {
  it("can save an edited source without connecting it", async () => {
    const onSave = vi.fn(saveStub);
    const editing = { ...blankConfig("postgres"), id: "pg0", name: "prod", host: "localhost" };
    render(<ConnectDialog editing={editing} connected onClose={noop} onSave={onSave} />);
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(onSave).toHaveBeenLastCalledWith(expect.anything(), expect.anything(), false);
    cleanup();
    render(<ConnectDialog editing={editing} connected onClose={noop} onSave={onSave} />);
    await userEvent.click(screen.getByRole("button", { name: "Save & reconnect" }));
    expect(onSave).toHaveBeenLastCalledWith(expect.anything(), expect.anything(), true);
    cleanup();
    render(<ConnectDialog editing={null} connected={false} onClose={noop} onSave={onSave} />);
    expect(screen.queryByRole("button", { name: "Save" })).toBeNull();
  });

  it("offers only the databases that can be connected", () => {
    render(<ConnectDialog editing={null} connected={false} onClose={noop} onSave={saveStub} />);
    for (const name of ["MySQL", "PostgreSQL", "SQLite", "MongoDB", "Redis"]) {
      expect(screen.getByRole("button", { name: new RegExp(`^${name}`) })).toBeTruthy();
    }
    expect(screen.queryByText("SQL Server")).toBeNull();
    expect(screen.queryByText("ClickHouse")).toBeNull();
  });

  it("shows the General fields for a server and switches to the other tabs", async () => {
    render(<ConnectDialog editing={null} connected={false} onClose={noop} onSave={saveStub} />);
    expect(screen.getByRole("dialog", { name: "New data source" })).toBeTruthy();
    expect(screen.getByText("Host")).toBeTruthy();
    expect(screen.getByLabelText("Password")).toBeTruthy();

    await userEvent.click(screen.getByRole("tab", { name: "SSH tunnel" }));
    expect(screen.getByText("Connect through an SSH tunnel")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Test tunnel" })).toBeTruthy();

    await userEvent.click(screen.getByRole("tab", { name: "SSL" }));
    expect(screen.getByText("Use SSL")).toBeTruthy();
    expect(screen.getByText("CA certificate")).toBeTruthy();

    await userEvent.click(screen.getByRole("tab", { name: "Advanced" }));
    expect(screen.getByText("Query timeout (seconds)")).toBeTruthy();
    expect(screen.queryByText(/Production: ask before anything/)).toBeNull();
  });

  it("saves the colour and the production mark picked on the General tab", async () => {
    const onSave = vi.fn(saveStub);
    const editing = { ...blankConfig("postgres"), id: "pg9", name: "prod", host: "localhost" };
    render(<ConnectDialog editing={editing} connected={false} onClose={noop} onSave={onSave} />);
    expect((screen.getByRole("radio", { name: "No colour" }) as HTMLInputElement).checked).toBe(true);
    await userEvent.click(screen.getByRole("radio", { name: "Red" }));
    await userEvent.click(screen.getByRole("checkbox", { name: /Production: ask before anything/ }));
    await userEvent.click(screen.getByRole("button", { name: "Save & connect" }));
    await waitFor(() => expect(onSave).toHaveBeenCalled());
    const saved = (onSave.mock.calls[0] as unknown[])[0] as { advanced: { color: string; production: boolean } };
    expect([saved.advanced.color, saved.advanced.production]).toEqual(["red", true]);
  });

  it("says a saved password lives in the Keychain without showing it, and offers to remove it", async () => {
    const editing = { ...blankConfig("postgres"), id: "pg1", name: "prod", host: "db.example.com" };
    render(<ConnectDialog editing={editing} connected={false} onClose={noop} onSave={saveStub} />);
    const box = screen.getByLabelText("Password") as HTMLInputElement;
    await waitFor(() => expect(box.placeholder).toBe("Saved in the macOS Keychain"));
    expect(box.value).toBe("");
    await userEvent.click(screen.getByRole("checkbox", { name: "Remove the saved value" }));
    expect(box.disabled).toBe(true);
  });

  it("warns about a remote server with no encryption and offers the way out", () => {
    const editing = { ...blankConfig("postgres"), id: "pg2", name: "remote", host: "db.example.com" };
    render(<ConnectDialog editing={editing} connected={false} onClose={noop} onSave={saveStub} />);
    expect(screen.getByText(/This connection is not encrypted/)).toBeTruthy();
    expect(screen.getByRole("checkbox", { name: /I accept this risk/ })).toBeTruthy();
  });

  it("fills the form from a pasted connection URL, then keeps showing it with the password hidden until asked", async () => {
    render(<ConnectDialog editing={null} connected={false} onClose={noop} onSave={saveStub} />);
    const box = screen.getByLabelText("Connection URL") as HTMLInputElement;
    await userEvent.click(box);
    await userEvent.paste("postgres://avn:p%40ss@db.example.com:22238/defaultdb?sslmode=require");
    expect((screen.getByLabelText("Host") as HTMLInputElement).value).toBe("db.example.com");
    expect((screen.getByLabelText("Port") as HTMLInputElement).value).toBe("22238");
    expect((screen.getByLabelText("User") as HTMLInputElement).value).toBe("avn");
    expect((screen.getByLabelText("Password") as HTMLInputElement).value).toBe("p@ss");
    expect((screen.getByLabelText("Database") as HTMLInputElement).value).toBe("defaultdb");
    expect(box.value).toBe("postgresql://avn:••••@db.example.com:22238/defaultdb?sslmode=require");
    await userEvent.click(screen.getByRole("button", { name: "Show password" }));
    expect(box.value).toContain("avn:p%40ss@");
  });

  it("keeps the real password when the URL shown is edited", async () => {
    render(<ConnectDialog editing={null} connected={false} onClose={noop} onSave={saveStub} />);
    const box = screen.getByLabelText("Connection URL") as HTMLInputElement;
    await userEvent.click(box);
    await userEvent.paste("postgres://avn:secret@db.example.com:5432/d");
    await userEvent.clear(box);
    await userEvent.type(box, "postgresql://avn:••••@other.example.com:5432/d{Enter}");
    expect((screen.getByLabelText("Host") as HTMLInputElement).value).toBe("other.example.com");
    expect((screen.getByLabelText("Password") as HTMLInputElement).value).toBe("secret");
  });

  it("says why a URL cannot be used, and keeps the text", async () => {
    render(<ConnectDialog editing={null} connected={false} onClose={noop} onSave={saveStub} />);
    const box = screen.getByLabelText("Connection URL") as HTMLInputElement;
    await userEvent.clear(box);
    await userEvent.type(box, "ftp://u:p@h/db{Enter}");
    expect(screen.getByRole("alert").textContent).toContain("not a supported database");
    expect(box.value).toContain("ftp://");
  });

  it("does not weaken a strict SSL mode when a Redis URL that only says TLS is applied", async () => {
    const editing = { ...blankConfig("redis"), id: "r1", name: "cache", host: "cache.example.com", ssl: { enabled: true, mode: "verify-full" as const, ca_cert: null, client_cert: null, client_key: null } };
    render(<ConnectDialog editing={editing} connected={false} onClose={noop} onSave={saveStub} />);
    const box = screen.getByLabelText("Connection URL") as HTMLInputElement;
    expect(box.value).toMatch(/^rediss:/);
    await userEvent.clear(box);
    await userEvent.type(box, "rediss://cache2.example.com:6379{Enter}");
    expect((screen.getByLabelText("Host") as HTMLInputElement).value).toBe("cache2.example.com");
    await userEvent.click(screen.getByRole("tab", { name: "SSL" }));
    expect((screen.getByLabelText(/mode/i) as HTMLSelectElement).value).toBe("verify-full");
  });

  it("turns SSL on with full certificate checking for a URL that only says TLS, even when SSL was off", async () => {
    render(<ConnectDialog editing={null} connected={false} onClose={noop} onSave={saveStub} />);
    await userEvent.click(screen.getByRole("button", { name: /Redis/ }));
    const box = screen.getByLabelText("Connection URL") as HTMLInputElement;
    await userEvent.click(box);
    await userEvent.paste("rediss://:pw@cache.example.com:6380/1");
    await userEvent.click(screen.getByRole("tab", { name: "SSL" }));
    expect((screen.getByLabelText(/mode/i) as HTMLSelectElement).value).toBe("verify-full");
    expect((screen.getByRole("checkbox", { name: /Use SSL/ }) as HTMLInputElement).checked).toBe(true);
  });

  it("starts a new data source on MySQL, but an edited one keeps its own database type", () => {
    const { unmount } = render(<ConnectDialog editing={null} connected={false} onClose={noop} onSave={saveStub} />);
    expect((screen.getByLabelText("Port") as HTMLInputElement).value).toBe("3306");
    expect((screen.getByLabelText("User") as HTMLInputElement).value).toBe("root");
    unmount();
    const editing = { ...blankConfig("postgres"), id: "pg9", name: "pg", host: "db.example.com" };
    render(<ConnectDialog editing={editing} connected={false} onClose={noop} onSave={saveStub} />);
    expect((screen.getByLabelText("Port") as HTMLInputElement).value).toBe("5432");
  });

  it("hides the network fields for a SQLite file", () => {
    const editing = { ...blankConfig("sqlite"), id: "s1", name: "local", file: "/tmp/a.db" };
    render(<ConnectDialog editing={editing} connected={false} onClose={noop} onSave={saveStub} />);
    expect(screen.getByLabelText("File")).toBeTruthy();
    expect(screen.queryByText("Host")).toBeNull();
  });

  it("runs the connection test and shows the server version", async () => {
    const editing = { ...blankConfig("postgres"), id: "pg3", name: "local", host: "localhost" };
    render(<ConnectDialog editing={editing} connected={false} onClose={noop} onSave={saveStub} />);
    await userEvent.click(screen.getByRole("button", { name: "Test connection" }));
    await waitFor(() => expect(screen.getByText(/Connected · PostgreSQL 16.1 · 12 ms/)).toBeTruthy());
  });

  it("forgets a test whose settings have changed since it started", async () => {
    let finish!: (v: { version: string; millis: number }) => void;
    vi.mocked(api.testConnection).mockReturnValueOnce(new Promise((r) => (finish = r)));
    render(<ConnectDialog editing={null} connected={false} onClose={noop} onSave={saveStub} />);
    await userEvent.type(screen.getByLabelText("Password"), "a");
    const host = screen.getByRole("textbox", { name: "Host" });
    await userEvent.click(screen.getByRole("button", { name: "Test connection" }));
    await userEvent.type(host, "x");
    await act(async () => finish({ version: "16.1", millis: 12 }));
    expect(screen.queryByText(/Connected ·/)).toBeNull();
  });
});

describe("AI access", () => {
  const select = () => screen.queryByLabelText("AI access") as HTMLSelectElement | null;
  const allow = () => screen.getByRole("option", { name: "Allow" }) as HTMLOptionElement;
  const show = (change: object = {}, driver: "postgres" | "mongodb" | "redis" | "sqlite" = "postgres") => {
    const base = blankConfig(driver);
    const editing = { ...base, id: "c1", name: "shop", host: "localhost", advanced: { ...base.advanced, ...change } };
    render(<ConnectDialog editing={editing} connected={false} onClose={noop} onSave={saveStub} />);
  };

  it("is off until picked, with all three choices", () => {
    show({}, "sqlite");
    expect(select()?.value).toBe("off");
    expect(allow().disabled).toBe(false);
  });

  it("does not offer Allow on a production source", () => {
    show({ production: true });
    expect(allow().disabled).toBe(true);
  });

  it("moves Allow to Ask when Production is ticked", async () => {
    show({ ai_access: "allow" });
    await userEvent.click(screen.getByRole("checkbox", { name: /Production: ask before anything/ }));
    expect(select()?.value).toBe("ask");
  });

  it("is absent for MongoDB and Redis", () => {
    for (const driver of ["mongodb", "redis"] as const) {
      show({}, driver);
      expect(select()).toBeNull();
      cleanup();
    }
  });
});
