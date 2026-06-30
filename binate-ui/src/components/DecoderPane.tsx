import { useState, useEffect, useRef, useCallback } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import {
  ArrowDown,
  Trash,
  MagnifyingGlass,
  CaretRight,
  CaretDown,
  Waveform,
} from "@phosphor-icons/react";
import { readToken } from "../theme";
import useThemeSignal from "../hooks/useThemeSignal";

interface DecodedField {
  name: string;
  value: string;
}

interface DecodedMessage {
  decoder_name: string;
  summary: string;
  raw: string;
  fields: DecodedField[];
  direction: string;
  timestamp: number;
  color: string;
}

interface DecoderInfo {
  id: string;
  name: string;
  enabled: boolean;
}

interface DecoderPaneProps {
  routerMode?: boolean;
}

/**
 * Cap retained decoded messages in the UI so a long high-baud session can't grow
 * the array (and DOM) without bound. Older messages scroll off; the backend
 * engine and any session log keep the full history.
 */
const MAX_DECODER_MESSAGES = 10_000;

export default function DecoderPane({ routerMode }: DecoderPaneProps) {
  const { t } = useTranslation();
  // Re-render (and thus rebuild colorMap from tokens) on theme change.
  useThemeSignal();
  const [messages, setMessages] = useState<DecodedMessage[]>([]);
  const [decoders, setDecoders] = useState<DecoderInfo[]>([]);
  const [autoScroll, setAutoScroll] = useState(true);
  const [searchText, setSearchText] = useState("");
  const [expandedMessages, setExpandedMessages] = useState<Set<string>>(new Set());
  const scrollRef = useRef<HTMLDivElement>(null);
  const fetchTimestampRef = useRef<number>(0);

  // Fetch decoder list on mount, refresh on decoders-changed event from
  // the backend (fired on import/delete), and keep a 5s safety poll.
  useEffect(() => {
    const fetchDecoders = async () => {
      try {
        const cmd = routerMode ? "router_decoder_list" : "decoder_list";
        const list = await invoke<DecoderInfo[]>(cmd);
        setDecoders(list);
      } catch {
        // not connected
      }
    };
    fetchDecoders();
    const interval = setInterval(fetchDecoders, 5000);

    let unlisten: UnlistenFn | undefined;
    listen("decoders-changed", () => {
      fetchDecoders();
    }).then((fn) => {
      unlisten = fn;
    });

    return () => {
      clearInterval(interval);
      if (unlisten) unlisten();
    };
  }, []);

  // Poll for decoded messages
  useEffect(() => {
    const poll = async () => {
      try {
        const decCmd = routerMode ? "router_decoder_messages" : "decoder_messages";
        const msgs = await invoke<DecodedMessage[]>(decCmd, {
          since: fetchTimestampRef.current,
          limit: 200,
        });
        if (msgs.length > 0) {
          setMessages((prev) => {
            const next = [...prev, ...msgs];
            return next.length > MAX_DECODER_MESSAGES
              ? next.slice(next.length - MAX_DECODER_MESSAGES)
              : next;
          });
          fetchTimestampRef.current = msgs[msgs.length - 1].timestamp + 1;
        }
      } catch {
        // not connected
      }
    };

    poll();
    const interval = setInterval(poll, 500);
    return () => clearInterval(interval);
  }, []);

  // Auto-scroll
  useEffect(() => {
    if (autoScroll && scrollRef.current) {
      scrollRef.current.scrollTop = scrollRef.current.scrollHeight;
    }
  }, [messages, autoScroll]);

  const handleClear = useCallback(() => {
    setMessages([]);
    fetchTimestampRef.current = 0;
  }, []);

  const handleToggleDecoder = useCallback(async (decoder: DecoderInfo) => {
    try {
      const disableCmd = routerMode ? "router_decoder_disable" : "decoder_disable";
      const enableCmd = routerMode ? "router_decoder_enable" : "decoder_enable";
      if (decoder.enabled) {
        await invoke(disableCmd, { id: decoder.id });
      } else {
        await invoke(enableCmd, { id: decoder.id });
      }
      setDecoders((prev) =>
        prev.map((d) =>
          d.id === decoder.id ? { ...d, enabled: !d.enabled } : d
        )
      );
    } catch {
      // ignore
    }
  }, []);

  // Identify a message by stable content, not its position in the filtered/
  // capped array — a search filter or the MAX_DECODER_MESSAGES front-trim shifts
  // indices, so index-keyed expand state would mark the wrong rows expanded.
  const messageKey = (m: DecodedMessage): string =>
    `${m.timestamp}-${m.direction}-${m.raw}`;

  const toggleExpand = useCallback((key: string) => {
    setExpandedMessages((prev) => {
      const next = new Set(prev);
      if (next.has(key)) {
        next.delete(key);
      } else {
        next.add(key);
      }
      return next;
    });
  }, []);

  const formatTime = (ts: number): string => {
    const d = new Date(ts);
    const h = d.getHours().toString().padStart(2, "0");
    const m = d.getMinutes().toString().padStart(2, "0");
    const s = d.getSeconds().toString().padStart(2, "0");
    const ms = d.getMilliseconds().toString().padStart(3, "0");
    return `${h}:${m}:${s}.${ms}`;
  };

  // Decoder ANSI-color names → concrete colors, resolved from theme tokens so
  // they track dark/light (gh #104). `themeSignal` forces a re-read on switch.
  const colorMap: Record<string, string> = {
    cyan: readToken("--accent", "#4ec9b0"),
    green: readToken("--syntax-comment", "#6a9955"),
    yellow: readToken("--syntax-function", "#dcdcaa"),
    red: readToken("--syntax-error", "#f44747"),
    blue: readToken("--info-blue", "#569cd6"),
    magenta: readToken("--syntax-keyword", "#c586c0"),
    white: readToken("--fg", "#f0f0f0"),
  };

  const filteredMessages = searchText
    ? messages.filter(
        (m) =>
          m.summary.toLowerCase().includes(searchText.toLowerCase()) ||
          m.decoder_name.toLowerCase().includes(searchText.toLowerCase()) ||
          m.raw.toLowerCase().includes(searchText.toLowerCase())
      )
    : messages;

  return (
    <div className="decoder-pane" data-testid="decoder-pane">
      <div className="decoder-pane-toolbar">
        <div className="decoder-pane-toolbar-left">
          <Waveform size={14} className="decoder-pane-icon" />
          <span className="decoder-pane-title">{t("decoderPane.title")}</span>
          {decoders.length > 0 && (
            <select
              className="decoder-select"
              data-testid="decoder-selector"
              onChange={(e) => {
                const decoder = decoders.find((d) => d.id === e.target.value);
                if (decoder) handleToggleDecoder(decoder);
              }}
              value=""
            >
              <option value="" disabled>
                {t("decoderPane.toggle")}
              </option>
              {decoders.map((d) => (
                <option key={d.id} value={d.id}>
                  {d.enabled ? "✓" : "✗"} {d.name}
                </option>
              ))}
            </select>
          )}
        </div>
        <div className="decoder-pane-toolbar-right">
          <div className="decoder-search-wrapper">
            <MagnifyingGlass size={12} className="decoder-search-icon" />
            <input
              type="text"
              className="decoder-search"
              placeholder={t("decoderPane.searchPlaceholder")}
              value={searchText}
              onChange={(e) => setSearchText(e.target.value)}
              data-testid="decoder-search"
            />
          </div>
          <button
            className={`hex-view-btn ${autoScroll ? "active" : ""}`}
            onClick={() => setAutoScroll(!autoScroll)}
            title={autoScroll ? t("decoderPane.autoScrollOn") : t("decoderPane.autoScrollOff")}
            data-testid="decoder-autoscroll-toggle"
          >
            <ArrowDown size={12} />
          </button>
          <button
            className="hex-view-btn"
            onClick={handleClear}
            title={t("decoderPane.clearMessages")}
            data-testid="decoder-clear-btn"
          >
            <Trash size={12} />
          </button>
        </div>
      </div>
      <div className="decoder-pane-content" ref={scrollRef} data-testid="decoder-pane-content">
        {filteredMessages.length === 0 ? (
          <div className="decoder-pane-empty">
            {messages.length === 0 ? t("decoderPane.noMessages") : t("decoderPane.noMatches")}
          </div>
        ) : (
          filteredMessages.map((msg, idx) => {
            const key = messageKey(msg);
            const isExpanded = expandedMessages.has(key);
            const msgColor = colorMap[msg.color] || colorMap.white;
            return (
              <div className="decoder-message" key={`${key}-${idx}`} data-testid="decoder-message">
                <div
                  className="decoder-message-header"
                  onClick={() => msg.fields.length > 0 && toggleExpand(key)}
                  style={{ cursor: msg.fields.length > 0 ? "pointer" : "default" }}
                >
                  {msg.fields.length > 0 && (
                    <span className="decoder-expand-icon">
                      {isExpanded ? <CaretDown size={10} /> : <CaretRight size={10} />}
                    </span>
                  )}
                  <span
                    className={`decoder-dir ${msg.direction === "TX" ? "hex-dir-tx" : "hex-dir-rx"}`}
                    data-testid="decoder-direction"
                  >
                    {msg.direction}
                  </span>
                  <span className="decoder-timestamp">
                    {formatTime(msg.timestamp)}
                  </span>
                  <span className="decoder-name" style={{ color: msgColor }} data-testid="decoder-name">
                    [{msg.decoder_name}]
                  </span>
                  <span className="decoder-summary" data-testid="decoder-summary">
                    {msg.summary}
                  </span>
                </div>
                {isExpanded && msg.fields.length > 0 && (
                  <div className="decoder-fields" data-testid="decoder-fields">
                    {msg.fields.map((f, fi) => (
                      <div className="decoder-field" key={fi}>
                        <span className="decoder-field-name">{f.name}:</span>
                        <span className="decoder-field-value">{f.value}</span>
                      </div>
                    ))}
                  </div>
                )}
              </div>
            );
          })
        )}
      </div>
    </div>
  );
}
