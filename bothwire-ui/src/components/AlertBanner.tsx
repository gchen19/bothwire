import { Info, Warning, XCircle, X } from "@phosphor-icons/react";
import { useTranslation } from "react-i18next";

interface AlertBannerProps {
  message: string;
  severity: "info" | "warning" | "error";
  onDismiss: () => void;
}

const iconMap = {
  info: <Info size={14} weight="fill" />,
  warning: <Warning size={14} weight="fill" />,
  error: <XCircle size={14} weight="fill" />,
};

const colorMap = {
  info: { bg: "var(--accent-tint)", border: "var(--accent)", text: "var(--accent)" },
  warning: { bg: "var(--warn-tint)", border: "var(--syntax-function)", text: "var(--syntax-function)" },
  error: { bg: "var(--err-orange-tint)", border: "var(--err-orange)", text: "var(--err-orange)" },
};

export default function AlertBanner({ message, severity, onDismiss }: AlertBannerProps) {
  const { t } = useTranslation();
  const colors = colorMap[severity];
  return (
    <div
      className="alert-banner"
      data-testid="alert-banner"
      data-severity={severity}
      style={{ background: colors.bg, borderLeft: `3px solid ${colors.border}` }}
    >
      <span className="alert-banner-icon" style={{ color: colors.text }}>
        {iconMap[severity]}
      </span>
      <span className="alert-banner-message">{message}</span>
      <button
        className="alert-banner-dismiss"
        onClick={onDismiss}
        title={t("alert.dismiss")}
        data-testid="alert-banner-dismiss"
      >
        <X size={12} />
      </button>
    </div>
  );
}
