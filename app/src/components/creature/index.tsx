import type { Mood } from "../../lib/activityMood";
import { compact } from "./compact";
import { delegate } from "./delegate";
import { other } from "./other";
import type { Act } from "./parts";
import { plan } from "./plan";
import { read } from "./read";
import { run } from "./run";
import { search } from "./search";
import { start } from "./start";
import { think } from "./think";
import { write } from "./write";

/** One way of moving for each thing an agent does. */
export const ACTS: Record<Mood, Act> = { think, plan, search, read, write, run, delegate, start, compact, other };
