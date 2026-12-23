import { useState, useEffect, useCallback } from "react";
import { X, Usb, RefreshCw, ChevronRight, ChevronDown } from "lucide-react";
import { useTranslation } from "react-i18next";
import { api, SerialConfig } from "../../lib/api";
import { CustomSelect } from "../ui/CustomSelect";

/** Baud rates offered by the backend (`serial::SUPPORTED_BAUDS`). */
const SERIAL_BAUDS = [9600, 19200, 38400, 57600, 115200, 230400];

interface SerialConnectModalProps {
  isOpen: boolean;
  onClose: () => void;
  onConnect: (config: SerialConfig) => Promise<void> | void;
}

/**
 * Serial-port setup dialog opened from the Quick Connect Serial entry.
 * Line settings stay hidden until this dialog is opened, and the session
 * starts only on an explicit Connect click.
 */
export function SerialConnectModal({ isOpen, onClose, onConnect }: SerialConnectModalProps) {
  const { t } = useTranslation();
  const [ports, setPorts] = useState<string[]>([]);
  const [port, setPort] = useState("");
  const [baudRate, setBaudRate] = useState("115200");
  const [dataBits, setDataBits] = useState("8");
  const [parity, setParity] = useState("none");
  const [stopBits, setStopBits] = useState("1");
  const [flowControl, setFlowControl] = useState("none");
  const [loading, setLoading] = useState(false);
  const [connecting, setConnecting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [advancedOpen, setAdvancedOpen] = useState(false);

  const loadPorts = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const next = await api.listSerialPorts();
      setPorts(next);
      setPort((prev) => (prev && next.includes(prev) ? prev : next[0] ?? ""));
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    if (!isOpen) return;
    setBaudRate("115200");
    setDataBits("8");
    setParity("none");
    setStopBits("1");
    setFlowControl("none");
    setAdvancedOpen(false);
    setError(null);
    setConnecting(false);
    void loadPorts();
  }, [isOpen, loadPorts]);

  useEffect(() => {
    if (!isOpen) return;
    function handleKeyDown(e: KeyboardEvent) {
      if (e.key === "Escape") onClose();
    }
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [isOpen, onClose]);

  if (!isOpen) return null;

  async function handleConnect() {
    if (!port) return;
    setConnecting(true);
    setError(null);
    try {
      await onConnect({
        portName: port,
        baudRate: parseInt(baudRate, 10),
        dataBits: Number(dataBits) as SerialConfig["dataBits"],
        parity: parity as SerialConfig["parity"],
        stopBits: Number(stopBits) as SerialConfig["stopBits"],
        flowControl: flowControl as SerialConfig["flowControl"],
      });
    } catch (e) {
      setError(String(e));
      setConnecting(false);
    }
  }

  const label =
    "mb-1 block font-mono text-[10px] uppercase tracking-wider text-[var(--text-muted)]";

  return (
    <div
      className="fixed inset-0 z-[60] flex items-center justify-center bg-black/60 backdrop-blur-sm p-4"
      onClick={onClose}
    >
      <div
        className="w-full max-w-sm rounded-2xl border border-[var(--border)] bg-[var(--surface-low)] p-5 shadow-2xl"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="mb-4 flex items-center justify-between">
          <div className="flex items-center gap-2.5">
            <div className="flex h-9 w-9 items-center justify-center rounded-xl bg-[var(--primary)]/15 text-[var(--primary)]">
              <Usb size={18} />
            </div>
            <h2 className="text-sm font-semibold text-[var(--text-primary)]">
              {t("terminal.serialTitle")}
            </h2>
          </div>
          <button
            onClick={onClose}
            className="rounded p-1 text-[var(--text-muted)] hover:bg-[var(--border)] hover:text-white cursor-pointer"
          >
            <X size={16} />
          </button>
        </div>

        <div className="space-y-4 text-xs">
          <div>
            <label className={label}>{t("terminal.serialPort")}</label>
            <div className="flex items-center gap-1.5">
              <div className="min-w-0 flex-1">
                <CustomSelect
                  value={port}
                  onChange={setPort}
                  options={ports.map((p) => ({ value: p, label: p }))}
                  placeholder={
                    loading ? t("terminal.serialScanning") : t("terminal.serialNoPorts")
                  }
                  disabled={loading || ports.length === 0}
                  searchable
                  className="w-full"
                />
              </div>
              <button
                type="button"
                onClick={() => void loadPorts()}
                title={t("terminal.serialRefreshPorts")}
                className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border border-[var(--border)] bg-[var(--surface-container)] text-[var(--text-muted)] hover:text-white transition-colors cursor-pointer"
              >
                <RefreshCw size={13} className={loading ? "animate-spin" : ""} />
              </button>
            </div>
          </div>

          <div>
            <label className={label}>{t("terminal.serialBaudRate")}</label>
            <CustomSelect
              value={baudRate}
              onChange={setBaudRate}
              options={SERIAL_BAUDS.map((b) => ({ value: String(b), label: String(b) }))}
              className="w-full"
            />
          </div>

          <div>
            <button
              type="button"
              onClick={() => setAdvancedOpen((v) => !v)}
              className="flex w-full items-center justify-between rounded-lg border border-[var(--border)] bg-[var(--surface-container)] px-3 py-2 text-xs font-medium text-[var(--text-primary)] hover:bg-[var(--surface-high)] transition-colors cursor-pointer"
            >
              <span>{t("terminal.serialAdvancedOptions")}</span>
              {advancedOpen ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
            </button>

            {advancedOpen && (
              <div className="mt-3 grid grid-cols-2 gap-3">
                <div>
                  <label className={label}>{t("terminal.serialDataBits")}</label>
                  <CustomSelect
                    value={dataBits}
                    onChange={setDataBits}
                    options={["5", "6", "7", "8"].map((d) => ({ value: d, label: d }))}
                    compact
                    className="w-full"
                  />
                </div>
                <div>
                  <label className={label}>{t("terminal.serialParity")}</label>
                  <CustomSelect
                    value={parity}
                    onChange={setParity}
                    options={[
                      { value: "none", label: "N" },
                      { value: "even", label: "E" },
                      { value: "odd", label: "O" },
                    ]}
                    compact
                    className="w-full"
                  />
                </div>
                <div>
                  <label className={label}>{t("terminal.serialStopBits")}</label>
                  <CustomSelect
                    value={stopBits}
                    onChange={setStopBits}
                    options={[
                      { value: "1", label: "1" },
                      { value: "2", label: "2" },
                    ]}
                    compact
                    className="w-full"
                  />
                </div>
                <div>
                  <label className={label}>{t("terminal.serialFlowControl")}</label>
                  <CustomSelect
                    value={flowControl}
                    onChange={setFlowControl}
                    options={[
                      { value: "none", label: t("terminal.serialFlowNone") },
                      { value: "software", label: "XON/XOFF" },
                      { value: "hardware", label: "RTS/CTS" },
                    ]}
                    compact
                    className="w-full"
                  />
                </div>
              </div>
            )}
          </div>

          {error && <p className="font-mono text-[10px] text-[var(--danger)] break-all">{error}</p>}
          {!loading && ports.length === 0 && !error && (
            <p className="font-mono text-[10px] text-[var(--text-muted)]">
              {t("terminal.serialNoPortsHint")}
            </p>
          )}
        </div>

        <div className="mt-5 flex items-center justify-between gap-2 border-t border-[var(--border)] pt-4">
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg border border-[var(--border)] bg-[var(--surface-container)] px-3.5 py-2 text-xs font-medium text-[var(--text-secondary)] hover:bg-[var(--surface-high)] hover:text-[var(--text-primary)] transition-colors cursor-pointer"
          >
            {t("common.close")}
          </button>
          <button
            type="button"
            onClick={() => void handleConnect()}
            disabled={!port || loading || connecting}
            className="flex items-center gap-1.5 rounded-lg bg-[var(--primary)] px-4 py-2 text-xs font-semibold text-[var(--on-primary)] hover:bg-[var(--primary-hover)] transition-colors disabled:opacity-40 disabled:cursor-not-allowed cursor-pointer"
          >
            <Usb size={13} />
            <span>{t("common.connect")}</span>
          </button>
        </div>
      </div>
    </div>
  );
}
