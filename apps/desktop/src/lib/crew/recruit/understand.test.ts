// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, test } from "bun:test";
import { nameFrom, understand } from "./understand.ts";

// The answers people typed into the recruit conversation, read as a person would: the name, the job and the project a
// sentence gives, never the whole sentence as a name ("Você é o Carlos" made a crewmate called "Você é o Carlos").
describe("a name in a sentence", () => {
	test.each([
		["Você é o Carlos", "Carlos"],
		["voce é a Ana", "Ana"],
		["vc é o Juninho", "Juninho"],
		["seu nome é Bia.", "Bia"],
		["pode se chamar Zé Carlos", "Zé Carlos"],
		["te chamo de Rex", "Rex"],
		["You are Ada", "Ada"],
		["you're the Reviewer", "Reviewer"],
		["call yourself Hal", "Hal"],
		["Your name is Grace Hopper!", "Grace Hopper"],
		["nome: Nina", "Nina"],
	])("%p is named %p", (text, name) => {
		expect(nameFrom(text)?.name).toBe(name);
	});

	test("a bare name is the name, capitalized as a name", () => {
		expect(nameFrom("carlos")?.name).toBe("Carlos");
		expect(nameFrom("Mary Jane")?.name).toBe("Mary Jane");
	});

	test("a sentence with no name in it has no name, so the question asks again instead of naming the crewmate after it", () => {
		expect(nameFrom("cuida do projeto todo dia e revisa tudo")).toBeUndefined();
		expect(nameFrom("I don't know, pick one for me")).toBeUndefined();
	});
});

describe("the job and the project in the same sentence", () => {
	test("Portuguese: name, then what it will do, then where", () => {
		expect(understand("vc é o Juninho e vai cuidar do projeto /srv/work/shop")).toEqual({
			name: "Juninho",
			role: "Cuidar do projeto",
			project: "/srv/work/shop",
		});
	});

	test("English: name and job", () => {
		expect(understand("You are Ada and will review every pull request.")).toEqual({
			name: "Ada",
			role: "Review every pull request",
		});
	});

	test("a git URL anywhere in the text is the project", () => {
		expect(understand("usa o repo https://github.com/codeatlasdev/atlas por favor").project).toBe(
			"https://github.com/codeatlasdev/atlas",
		);
		expect(understand("work on git@github.com:me/app.git").project).toBe("git@github.com:me/app.git");
	});

	test("a job without a name says no name", () => {
		expect(understand("revisar todos os PRs").name).toBeUndefined();
	});
});

// Regression (audit 1.5.0-alpha.32, L5-024): a job said as "você é um revisor de código" named the crewmate
// "Um Revisor" and skipped the name question; "não sei" and "tanto faz" became names.
describe("what is never a name, and names that only look like one", () => {
	test.each([
		["você é um revisor de código"],
		["você é uma desenvolvedora backend"],
		["vc é um agente que cuida do CI"],
		["você é o revisor do time"],
		["você é responsável pelos PRs"],
		["você é meu assistente"],
		["você vai ser um robô de deploy"],
		["você é muito importante"],
		["you are a code reviewer"],
		["you're an SRE who watches the logs"],
		["you are the reviewer of this repo"],
		["you are responsible for CI"],
		["you will be reviewing pull requests"],
		["you are going to fix bugs"],
		["quero alguém que revise os PRs"],
		["preciso de um revisor"],
		["quero um revisor"],
		["someone to fix CI"],
		["cuida dos bugs"],
		["revisar o código"],
		["não sei"],
		["sei lá"],
		["tanto faz"],
		["escolhe você"],
		["qualquer um"],
		["como quiser"],
		["pode se chamar de como quiser"],
		["whatever"],
		["you choose"],
		["idk"],
		["surprise me"],
		["quem é você?"],
		["o que você sabe fazer"],
		["qual nome você quer?"],
		["what can you do"],
		["who are you?"],
		["why do you need a name?"],
		["oi"],
		["hello"],
	])("%p gives no name", (text) => {
		expect(nameFrom(text)?.name).toBeUndefined();
	});

	test.each([
		["Reviewer", "Reviewer"],
		["revisor", "Revisor"],
		["você é o Revisor", "Revisor"],
		["Uma", "Uma"],
		["você é a Uma", "Uma"],
		["An", "An"],
		["you are An", "An"],
		["Alguém", "Alguém"],
		["A. J.", "A. J."],
		["O'Brien", "OBrien"],
		["que tal Nina?", "Nina"],
		["Nina?", "Nina"],
		["you are a code reviewer and your name is Bob", "Bob"],
		["você é um revisor, pode se chamar Caio", "Caio"],
		["Sage", "Sage"],
	])("%p is named %p", (text, name) => {
		expect(nameFrom(text)?.name).toBe(name);
	});
});
