import { Component, type ErrorInfo, type ReactNode } from "react";
import type { FrontendErrorContext } from "../lib/bridge";
import { captureFrontendError } from "../lib/frontend-errors";

type Props = {
  children: ReactNode;
  fallback: (error: unknown) => ReactNode;
  context: FrontendErrorContext;
};
type State = { failure: { error: unknown } | null };

export class RenderErrorBoundary extends Component<Props, State> {
  state: State = { failure: null };

  static getDerivedStateFromError(error: unknown): State {
    return { failure: { error } };
  }

  componentDidCatch(error: unknown, info: ErrorInfo) {
    const { context } = this.props;
    captureFrontendError(context === "root" ? "root_boundary" : "workspace_boundary", error, context);
    if (import.meta.env.DEV) console.error("界面渲染失败", error, info.componentStack);
  }

  render() {
    return this.state.failure ? this.props.fallback(this.state.failure.error) : this.props.children;
  }
}
