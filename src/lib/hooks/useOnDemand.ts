import { useRef, useState } from "react";
import { errorMessage } from "@/lib/api";

export interface Answer<T> {
  /** What the question was asked about: a refresh or reconnect brings a new one. */
  about: object;
  data?: T;
  error?: string;
}

/** Things asked for only when wanted, one answer for each key. */
export function useOnDemand<T>() {
  const [answers, setAnswers] = useState<Map<string, Answer<T>>>(new Map());
  const asked = useRef(new Map<string, object>());

  /** Ask, unless this has been asked already. */
  const ensure = (key: string, about: object, ask: () => Promise<T>) => {
    if (asked.current.get(key) === about) return;
    asked.current.set(key, about);
    const put = (answer: Omit<Answer<T>, "about">) => {
      // An older answer must not replace a newer question.
      if (asked.current.get(key) === about) setAnswers((m) => new Map(m).set(key, { about, ...answer }));
    };
    put({});
    ask().then(
      (data) => put({ data }),
      (e) => put({ error: errorMessage(e) }),
    );
  };

  /** A failure is forgotten, so closing and opening again tries again. */
  const forgetFailure = (key: string) => {
    if (!answers.get(key)?.error) return;
    asked.current.delete(key);
    setAnswers((m) => {
      const next = new Map(m);
      next.delete(key);
      return next;
    });
  };

  const get = (key: string, about: object) => {
    const answer = answers.get(key);
    return answer?.about === about ? answer : undefined;
  };

  return { get, ensure, forgetFailure };
}
