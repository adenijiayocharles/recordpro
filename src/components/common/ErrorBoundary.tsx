import { Component, type ReactNode } from "react";
import { Button } from "@/components/common/ui";
import { logScreenError } from "@/lib/app/screenError";

interface Props {
  children: ReactNode;
  /** What failed, in a few words: "the Orders tab". */
  what: string;
  /** Shown as the button when the whole window failed; otherwise Try again re-renders the children. */
  reload?: boolean;
}

interface State {
  error: Error | null;
}

/**
 * Catches an error thrown while a part of the window draws, so that part shows a message
 * instead of the whole app going blank. Errors in event handlers and promises are not
 * caught by React; `App` reports those from its own listeners.
 */
export class ErrorBoundary extends Component<Props, State> {
  state: State = { error: null };

  static getDerivedStateFromError(error: unknown): State {
    return { error: error instanceof Error ? error : new Error(String(error)) };
  }

  componentDidCatch(error: unknown, info: { componentStack?: string | null }) {
    console.error(`RecordPro: ${this.props.what} failed to draw`, error, info.componentStack);
    logScreenError("draw", error);
  }

  render() {
    const { error } = this.state;
    if (!error) return this.props.children;
    return (
      <div className="grid-message error" role="alert">
        <strong>Something went wrong in {this.props.what}</strong>
        <span>{error.message || "An unexpected error stopped it from drawing."}</span>
        {this.props.reload ? (
          <Button type="button" onClick={() => window.location.reload()}>
            Reload the app
          </Button>
        ) : (
          <Button type="button" onClick={() => this.setState({ error: null })}>
            Try again
          </Button>
        )}
      </div>
    );
  }
}
