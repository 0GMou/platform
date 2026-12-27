# Simulacros

[English](exams.md) · [Volver al README](../README.es.md)

Primero se crean todas las máquinas y se prepara cada tarea; el reloj empieza después, cuando tú digas. Cada ejercicio tiene su propio punto de partida, así que un error en uno no afecta a los demás, y puedes volver a uno anterior tal como lo dejaste. Al entregar, o al acabar el tiempo, las máquinas se congelan, ya no puedes entrar y se corrige. El resultado muestra solo lo que diga la certificación, que puede ser nada, como en el examen real. Mientras hay un simulacro abierto, no se pueden hacer los tests ni los ejercicios de esa certificación, que podrían dar las respuestas.

- **Tareas:** si la certificación tiene más de las que caben en un simulacro, se sortean cada vez, tantas de cada tema como diga y siempre con una duración y una dificultad parecidas. Puedes repetir un intento con las mismas.
- **Tiempo:** si el simulacro lo pide, se ve en una ventana pequeña por encima de las demás. En Linux hace falta un escritorio con X11 o con XWayland, como GNOME. Se detiene mientras la aplicación prepara las máquinas de una tarea, y entonces ni la tarea ni las máquinas están disponibles. Salvo que se pueda pausar, sigue aunque cierres la aplicación.
- **Internet:** si el simulacro lo pide, las máquinas se quedan sin internet. Si pide cortarlo en todo el equipo, solo se corta si lo activas y lo confirmas. Lo hace un proceso aparte, que necesita el permiso de administrador y solo sabe hacer eso. El sistema deshace el corte en cuanto ese proceso termina, también si la aplicación se cierra a la fuerza. En Linux ese proceso es `nft`, y el permiso lo pide `pkexec`; si falta alguno de los dos, o si las máquinas están en un servidor, solo se corta en las máquinas.
