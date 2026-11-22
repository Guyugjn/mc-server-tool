import { useId, type ReactNode } from "react";
import clsx from "clsx";
import "./settings-layout.css";

export function SettingGroup({ title, description, headingLevel = 2, action, children }: {
  title: string;
  description?: string;
  headingLevel?: 2 | 3;
  action?: ReactNode;
  children: ReactNode;
}) {
  const titleId = useId();
  const Heading = headingLevel === 2 ? "h2" : "h3";
  return (
    <section className="settings-group" aria-labelledby={titleId}>
      <header className="settings-group-heading">
        <div className="settings-copy">
          <Heading id={titleId} className="settings-group-title">{title}</Heading>
          {description && <p className="settings-description">{description}</p>}
        </div>
        {action && <div className="settings-controls">{action}</div>}
      </header>
      <div className="settings-group-content">{children}</div>
    </section>
  );
}

export function SettingRow({ title, description, controls, controlClassName }: {
  title: ReactNode;
  description?: ReactNode;
  controls?: ReactNode;
  controlClassName?: string;
}) {
  return (
    <div className="settings-row">
      <div className="settings-copy">
        <div className="settings-row-title">{title}</div>
        {description != null && <div className="settings-description">{description}</div>}
      </div>
      {controls != null && <div className={clsx("settings-controls", controlClassName)}>{controls}</div>}
    </div>
  );
}
