import type * as z from "zod/mini";
import { EdgeUnitSchema } from "./building-edge";

export const BuildingUnitSchema = EdgeUnitSchema;
export type BuildingUnit = z.infer<typeof BuildingUnitSchema>;
