import streamDeck from "@elgato/streamdeck";
import { SensorGroup } from "./actions/group.ts";
import { startClient } from "./actions/runtime.ts";
import { SensorDisplay } from "./actions/sensor.ts";

streamDeck.logger.setLevel("info");
streamDeck.actions.registerAction(new SensorDisplay());
streamDeck.actions.registerAction(new SensorGroup());
await streamDeck.connect();
startClient();
