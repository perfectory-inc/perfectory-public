import type { z } from "zod";
import { EdgeUnitSchema } from "./building-edge";

export const BuildingUnitSchema = EdgeUnitSchema;
export type BuildingUnit = z.infer<typeof BuildingUnitSchema>;
