import streamDeck from "@elgato/streamdeck";
import { SensorDisplay, startClient } from "./actions/sensor.ts";

streamDeck.logger.setLevel("info");
streamDeck.actions.registerAction(new SensorDisplay());
await streamDeck.connect();
startClient();
